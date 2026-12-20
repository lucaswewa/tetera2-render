//! The chunk fetcher, without its platform (tetera2's ADR-0002, decision 5; tetera2-protocol's
//! `docs/protocol.md`, The data socket and Meshes). `socket.rs` does what it asks for, as for the
//! subscription, and tells it what happened, so its tests run natively.
//!
//! - **What the scene needs:** each `mesh` entity's mesh frame, which its data names, and the
//!   clusters that each mesh frame lists, once it's here. A mesh frame is kept while an entity
//!   names it, and a cluster while a mesh frame kept lists it, so entities that share a chunk
//!   share its request and its copy. The world drawn keeps each mesh frame decoded until the
//!   fetcher lets it go.
//! - **By priority:** mesh frames first, as they name the clusters, then the clusters, the
//!   coarsest level's first. Every level is fetched, until R4.1 chooses them by the view.
//! - **Clusters go to the GPU,** decoded with the protocol's decoders, so they're fetched only
//!   while there's a device. A lost device takes them with it, and they're fetched again for the
//!   next one.
//! - **A request no longer needed is cancelled,** and its response is never decoded, even when its
//!   content crossed the cancellation.
//! - **The data socket** sends the core's token first, as the subscription's does, then asks for
//!   what's needed. A lost socket loses its requests: they're asked for again on the next one,
//!   after a pause. A socket the core closes with 1008 is a refusal, until the next connect. A
//!   response that answers no request, or a frame that can't be read, closes it, to ask again.
//! - **Content the core hasn't, or can't read,** is an error for the page, and isn't asked for
//!   again until the next socket.
//! - **Each socket and pause has a number,** so that the events of one given up are ignored.

use std::collections::BTreeMap;
use std::time::Duration;

use tetera2_protocol::data::{Answer, Requests, Response};
use tetera2_protocol::mesh::{Cluster, Contents, Mesh};
use tetera2_protocol::{EntityId, Handle};
use tetera2_render::{Applied, Scene};

use crate::messages::FromRenderer;
use crate::subscription::{Core, REFUSED, pause_after};

/// A mesh frame's priority: above every cluster's, since it names them.
const MESH: u32 = u32::MAX;

/// What the fetcher asks the worker to do.
#[derive(Debug, PartialEq)]
pub enum Effect {
    /// Opens a WebSocket to `url`, whose binary messages come as bytes, and whose events come
    /// back with its number.
    Open { socket: u64, url: String },
    /// Sends a text message on the socket: the token.
    Text { socket: u64, text: String },
    /// Sends a binary message on the socket: a frame.
    Binary { socket: u64, frame: Vec<u8> },
    /// Closes the socket. Its events from then on are ignored.
    Close { socket: u64 },
    /// Calls [`Fetcher::due`] with the pause's number once `after` has passed.
    Wait { pause: u64, after: Duration },
    /// Uploads a cluster to the GPU's cache, by its handle.
    Upload { handle: Handle, contents: Contents },
    /// Destroys a cluster's buffers in the GPU's cache.
    Release { handle: Handle },
    /// Gives the world drawn a mesh frame decoded, by its handle.
    Keep { handle: Handle, mesh: Mesh },
    /// Takes a mesh frame from the world drawn: nothing names it now.
    LetGo { handle: Handle },
    /// Tells the page.
    Post(FromRenderer),
}

/// What the fetcher has done, and has, for the page.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Statistics {
    /// Requests sent.
    pub requested: u64,
    /// Chunks received and decoded.
    pub received: u64,
    /// Requests cancelled, since nothing needed their chunks any more.
    pub cancelled: u64,
    /// Needs met by a chunk that was here or asked for already, so not fetched again.
    pub cached: u64,
    /// Requests not answered yet.
    pub in_flight: usize,
    /// Clusters on the GPU.
    pub on_gpu: usize,
    /// Whether the data socket is open.
    pub connected: bool,
}

/// Where the data socket is.
#[derive(Debug, Clone, Copy)]
enum Socket {
    /// There's none: no core yet, a refusal, or a stop.
    Idle,
    Opening {
        socket: u64,
    },
    /// The token is sent, and the requests.
    Open {
        socket: u64,
    },
    /// The socket was lost: it's opened again once the pause is due.
    Pausing {
        pause: u64,
    },
}

/// Which chunks a chunk is among.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mesh,
    Cluster,
}

/// Where a chunk is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fetch {
    /// Needed, but not asked for: no socket is open, or for a cluster, there's no device.
    Wanted,
    /// Asked for, by the request with this id.
    Requested(u32),
    /// The core hasn't it, or couldn't read it, or it can't be decoded: not asked for again until
    /// the next socket.
    Missing,
    /// A mesh frame decoded, or a cluster on the GPU.
    Here,
}

/// A chunk that something needs.
#[derive(Debug)]
struct Chunk {
    /// For a mesh frame, the entities that name it; for a cluster, its listings in the mesh frames
    /// here.
    users: usize,
    priority: u32,
    fetch: Fetch,
}

/// The worker's chunk fetcher.
#[derive(Debug)]
pub struct Fetcher {
    core: Option<Core>,
    socket: Socket,
    /// The requests in flight on the open socket.
    requests: Requests,
    /// Each mesh entity's mesh frame.
    entities: BTreeMap<EntityId, Handle>,
    meshes: BTreeMap<Handle, Chunk>,
    /// The clusters that each mesh frame here lists, with their priorities.
    listed: BTreeMap<Handle, Vec<(Handle, u32)>>,
    clusters: BTreeMap<Handle, Chunk>,
    /// Whether there's a device to upload clusters to.
    device: bool,
    /// The counts, and the clusters on the GPU.
    statistics: Statistics,
    /// The statistics last posted.
    posted: Option<Statistics>,
    /// The last number given to a socket or a pause.
    numbered: u64,
    /// Pauses since the core last answered: the next one's length.
    pauses: u32,
}

impl Default for Fetcher {
    fn default() -> Self {
        Fetcher {
            core: None,
            socket: Socket::Idle,
            requests: Requests::new(),
            entities: BTreeMap::new(),
            meshes: BTreeMap::new(),
            listed: BTreeMap::new(),
            clusters: BTreeMap::new(),
            device: false,
            statistics: Statistics::default(),
            posted: None,
            numbered: 0,
            pauses: 0,
        }
    }
}

impl Fetcher {
    /// Fetches from `core`, in place of the core it fetched from. What's here stays, since a
    /// handle names the same content on any core, and what was asked for is asked for again.
    pub fn connect(&mut self, core: Core) -> Vec<Effect> {
        let mut effects = self.leave();
        self.core = Some(core);
        self.pauses = 0;
        effects.extend(self.open());
        self.finish(effects)
    }

    /// Stops fetching: the socket closes, with its requests. What the scene needs is kept, as the
    /// subscription keeps the scene.
    pub fn stop(&mut self) -> Vec<Effect> {
        self.core = None;
        let effects = self.leave();
        self.finish(effects)
    }

    /// There's a device to upload clusters to, or the one there was is gone, and the clusters on
    /// it with it.
    pub fn device(&mut self, ready: bool) -> Vec<Effect> {
        if ready == self.device {
            return vec![];
        }
        self.device = ready;
        let mut effects = Vec::new();
        if ready {
            self.ask_all(Kind::Cluster, &mut effects);
        } else {
            let open = self.open_socket();
            for chunk in self.clusters.values_mut() {
                match chunk.fetch {
                    Fetch::Requested(id) => {
                        if let (Some(socket), Some(cancel)) = (open, self.requests.cancel(id)) {
                            self.statistics.cancelled += 1;
                            let frame = cancel.encode();
                            effects.push(Effect::Binary { socket, frame });
                        }
                        chunk.fetch = Fetch::Wanted;
                    }
                    Fetch::Here => {
                        self.statistics.on_gpu -= 1;
                        chunk.fetch = Fetch::Wanted;
                    }
                    Fetch::Wanted | Fetch::Missing => {}
                }
            }
        }
        self.finish(effects)
    }

    /// The scene has changed as `applied` says: the mesh frames that its entities name now.
    pub fn follow(&mut self, scene: &Scene, applied: &Applied) -> Vec<Effect> {
        let mut effects = Vec::new();
        let named = applied
            .added
            .iter()
            .map(|(id, _)| id)
            .chain(&applied.changed);
        for &id in named {
            let mesh = scene.get(id).and_then(tetera2_render::mesh_frame);
            self.name(id, mesh, &mut effects);
        }
        for &id in &applied.removed {
            self.name(id, None, &mut effects);
        }
        self.finish(effects)
    }

    /// The socket has opened: the token goes first, then the requests.
    pub fn opened(&mut self, socket: u64) -> Vec<Effect> {
        if !matches!(self.socket, Socket::Opening { socket: opening } if opening == socket) {
            return vec![];
        }
        self.socket = Socket::Open { socket };
        let mut effects = Vec::new();
        if let Some(text) = self.core.as_ref().and_then(Core::authorization) {
            effects.push(Effect::Text { socket, text });
        }
        self.ask_all(Kind::Mesh, &mut effects);
        self.ask_all(Kind::Cluster, &mut effects);
        self.finish(effects)
    }

    /// A binary message from the core on `socket`: a response.
    pub fn received(&mut self, socket: u64, bytes: &[u8]) -> Vec<Effect> {
        if self.open_socket() != Some(socket) {
            return vec![];
        }
        let response = match Response::decode(bytes) {
            Ok(response) => response,
            Err(e) => {
                return self.reopen(format!(
                    "The core sent what the data socket can't read: {e}"
                ));
            }
        };
        let answer = match self.requests.answer(&response) {
            Ok(answer) => answer,
            Err(e) => return self.reopen(format!("The core sent a response to nothing: {e}")),
        };
        self.pauses = 0;
        let (id, handle) = (response.id, response.handle);
        let mut effects = Vec::new();
        match answer {
            Answer::Content(content) => self.arrived(id, handle, content, &mut effects),
            Answer::NotFound => {
                let why = "the core hasn't it, or the session may not read it";
                self.fail(id, handle, why, &mut effects);
            }
            Answer::Failed => self.fail(id, handle, "the core couldn't read it", &mut effects),
            // Nothing needs it now, or it's asked for again: never decoded.
            Answer::Cancelled => {}
        }
        self.finish(effects)
    }

    /// The socket has closed, with `code` and `reason`, or was lost.
    pub fn closed(&mut self, socket: u64, code: u16, reason: &str) -> Vec<Effect> {
        let on = match self.socket {
            Socket::Opening { socket } | Socket::Open { socket } => Some(socket),
            Socket::Idle | Socket::Pausing { .. } => None,
        };
        if on != Some(socket) {
            return vec![];
        }
        self.socket = Socket::Idle;
        self.forget();
        let effects = if code == REFUSED {
            let reason = if reason.is_empty() {
                code.to_string()
            } else {
                format!("{code}, {reason}")
            };
            let message = format!("The core refused the data socket and closed it ({reason})");
            vec![Effect::Post(FromRenderer::Error { message })]
        } else {
            self.pause()
        };
        self.finish(effects)
    }

    /// A pause has ended: the socket is opened again.
    pub fn due(&mut self, pause: u64) -> Vec<Effect> {
        match self.socket {
            Socket::Pausing { pause: pausing } if pausing == pause => {
                let effects = self.open();
                self.finish(effects)
            }
            _ => vec![],
        }
    }

    /// The statistics as they are now.
    pub fn statistics(&self) -> Statistics {
        Statistics {
            in_flight: self.requests.in_flight(),
            connected: self.open_socket().is_some(),
            ..self.statistics
        }
    }

    /// Entity `id` names the mesh frame `mesh` now, or none.
    fn name(&mut self, id: EntityId, mesh: Option<Handle>, effects: &mut Vec<Effect>) {
        let before = match mesh {
            Some(mesh) => self.entities.insert(id, mesh),
            None => self.entities.remove(&id),
        };
        if before == mesh {
            return;
        }
        if let Some(mesh) = mesh {
            self.need(Kind::Mesh, mesh, MESH, effects);
        }
        if let Some(before) = before {
            self.unneed(Kind::Mesh, before, effects);
        }
    }

    /// One more user needs the chunk `handle`: it's asked for if it's new.
    fn need(&mut self, kind: Kind, handle: Handle, priority: u32, effects: &mut Vec<Effect>) {
        let chunk = self.chunks(kind).entry(handle).or_insert(Chunk {
            users: 0,
            priority,
            fetch: Fetch::Wanted,
        });
        chunk.users += 1;
        let (users, fetch) = (chunk.users, chunk.fetch);
        if users == 1 {
            self.ask(kind, handle, effects);
        } else if matches!(fetch, Fetch::Requested(_) | Fetch::Here) {
            self.statistics.cached += 1;
        }
    }

    /// One user fewer needs the chunk `handle`. Once none does, it's cancelled if it's asked for,
    /// and let go if it's here: a mesh frame's clusters, and a cluster's buffers.
    fn unneed(&mut self, kind: Kind, handle: Handle, effects: &mut Vec<Effect>) {
        let chunks = self.chunks(kind);
        let Some(chunk) = chunks.get_mut(&handle) else {
            return;
        };
        chunk.users = chunk.users.saturating_sub(1);
        if chunk.users > 0 {
            return;
        }
        let fetch = chunk.fetch;
        chunks.remove(&handle);
        match (fetch, kind) {
            (Fetch::Requested(id), _) => self.cancel(id, effects),
            (Fetch::Here, Kind::Mesh) => {
                for (cluster, _) in self.listed.remove(&handle).unwrap_or_default() {
                    self.unneed(Kind::Cluster, cluster, effects);
                }
                effects.push(Effect::LetGo { handle });
            }
            (Fetch::Here, Kind::Cluster) => {
                self.statistics.on_gpu -= 1;
                effects.push(Effect::Release { handle });
            }
            (Fetch::Wanted | Fetch::Missing, _) => {}
        }
    }

    /// Asks for the chunk `handle` if it's needed and not asked for, and can be: on an open
    /// socket and, for a cluster, with a device.
    fn ask(&mut self, kind: Kind, handle: Handle, effects: &mut Vec<Effect>) {
        let Some(socket) = self.open_socket() else {
            return;
        };
        if kind == Kind::Cluster && !self.device {
            return;
        }
        let chunks = match kind {
            Kind::Mesh => &mut self.meshes,
            Kind::Cluster => &mut self.clusters,
        };
        let Some(chunk) = chunks.get_mut(&handle) else {
            return;
        };
        if chunk.fetch != Fetch::Wanted {
            return;
        }
        let request = self.requests.request(handle, chunk.priority);
        chunk.fetch = Fetch::Requested(request.id);
        self.statistics.requested += 1;
        let frame = request.encode();
        effects.push(Effect::Binary { socket, frame });
    }

    /// Asks for each chunk of `kind` that's needed and not asked for.
    fn ask_all(&mut self, kind: Kind, effects: &mut Vec<Effect>) {
        let handles: Vec<Handle> = self.chunks(kind).keys().copied().collect();
        for handle in handles {
            self.ask(kind, handle, effects);
        }
    }

    /// Cancels request `id`, whose chunk nothing needs now.
    fn cancel(&mut self, id: u32, effects: &mut Vec<Effect>) {
        let Some(socket) = self.open_socket() else {
            return;
        };
        if let Some(cancel) = self.requests.cancel(id) {
            self.statistics.cancelled += 1;
            let frame = cancel.encode();
            effects.push(Effect::Binary { socket, frame });
        }
    }

    /// The content of request `id`, for the chunk `handle`: a mesh frame, whose clusters are then
    /// needed, or a cluster, uploaded.
    fn arrived(&mut self, id: u32, handle: Handle, content: &[u8], effects: &mut Vec<Effect>) {
        match self.asked(id, &handle) {
            Some(Kind::Mesh) => match Mesh::decode(content) {
                Ok(mesh) => {
                    self.here(Kind::Mesh, handle);
                    let listed = listing(&mesh);
                    effects.push(Effect::Keep { handle, mesh });
                    for &(cluster, priority) in &listed {
                        self.need(Kind::Cluster, cluster, priority, effects);
                    }
                    self.listed.insert(handle, listed);
                }
                Err(e) => self.fail(id, handle, &format!("it isn't a mesh: {e}"), effects),
            },
            Some(Kind::Cluster) => {
                let decoded = Cluster::decode(content).map_err(|e| e.to_string());
                match decoded.and_then(|cluster| cluster.contents().map_err(|e| e.to_string())) {
                    Ok(contents) => {
                        self.here(Kind::Cluster, handle);
                        self.statistics.on_gpu += 1;
                        effects.push(Effect::Upload { handle, contents });
                    }
                    Err(e) => self.fail(id, handle, &format!("it isn't a cluster: {e}"), effects),
                }
            }
            None => {}
        }
    }

    /// The chunk of request `id` can't be had, for `why`: it's missing until the next socket.
    fn fail(&mut self, id: u32, handle: Handle, why: &str, effects: &mut Vec<Effect>) {
        if let Some(kind) = self.asked(id, &handle)
            && let Some(chunk) = self.chunks(kind).get_mut(&handle)
        {
            chunk.fetch = Fetch::Missing;
            let message = format!("The chunk {handle} can't be fetched: {why}");
            effects.push(Effect::Post(FromRenderer::Error { message }));
        }
    }

    /// Which chunks the chunk `handle` that request `id` asked for is among, if it's still asked
    /// for by it.
    fn asked(&self, id: u32, handle: &Handle) -> Option<Kind> {
        let asked = Some(Fetch::Requested(id));
        [Kind::Mesh, Kind::Cluster].into_iter().find(|&kind| {
            let chunks = match kind {
                Kind::Mesh => &self.meshes,
                Kind::Cluster => &self.clusters,
            };
            chunks.get(handle).map(|chunk| chunk.fetch) == asked
        })
    }

    /// The chunk `handle` is here: decoded, and for a cluster, uploaded.
    fn here(&mut self, kind: Kind, handle: Handle) {
        if let Some(chunk) = self.chunks(kind).get_mut(&handle) {
            chunk.fetch = Fetch::Here;
            self.statistics.received += 1;
        }
    }

    fn chunks(&mut self, kind: Kind) -> &mut BTreeMap<Handle, Chunk> {
        match kind {
            Kind::Mesh => &mut self.meshes,
            Kind::Cluster => &mut self.clusters,
        }
    }

    /// The socket's requests are gone with it: what they asked for, and what was missing, is
    /// needed again.
    fn forget(&mut self) {
        self.requests = Requests::new();
        for chunk in self.meshes.values_mut().chain(self.clusters.values_mut()) {
            if matches!(chunk.fetch, Fetch::Requested(_) | Fetch::Missing) {
                chunk.fetch = Fetch::Wanted;
            }
        }
    }

    /// Opens a socket to the core.
    fn open(&mut self) -> Vec<Effect> {
        let Some(url) = self.core.as_ref().map(Core::content_socket) else {
            return vec![];
        };
        let socket = self.number();
        self.socket = Socket::Opening { socket };
        vec![Effect::Open { socket, url }]
    }

    /// Closes the socket, if there is one, and forgets its requests.
    fn leave(&mut self) -> Vec<Effect> {
        let effects = match self.socket {
            Socket::Opening { socket } | Socket::Open { socket } => vec![Effect::Close { socket }],
            Socket::Idle | Socket::Pausing { .. } => vec![],
        };
        self.socket = Socket::Idle;
        self.forget();
        effects
    }

    /// The core sent what can't be trusted: says so, closes the socket, and opens another after a
    /// pause, to ask again.
    fn reopen(&mut self, message: String) -> Vec<Effect> {
        let mut effects = self.leave();
        effects.push(Effect::Post(FromRenderer::Error { message }));
        effects.extend(self.pause());
        self.finish(effects)
    }

    /// Waits before the socket is opened again: longer each time the core doesn't answer.
    fn pause(&mut self) -> Vec<Effect> {
        let after = pause_after(self.pauses);
        self.pauses = self.pauses.saturating_add(1);
        let pause = self.number();
        self.socket = Socket::Pausing { pause };
        vec![Effect::Wait { pause, after }]
    }

    /// The open socket's number, if one is open.
    fn open_socket(&self) -> Option<u64> {
        match self.socket {
            Socket::Open { socket } => Some(socket),
            _ => None,
        }
    }

    /// `effects`, then the statistics, if they're not what was last posted.
    fn finish(&mut self, mut effects: Vec<Effect>) -> Vec<Effect> {
        let statistics = self.statistics();
        if self.posted != Some(statistics) {
            self.posted = Some(statistics);
            effects.push(Effect::Post(FromRenderer::Chunks(statistics)));
        }
        effects
    }

    /// The next number, for a socket or a pause.
    fn number(&mut self) -> u64 {
        self.numbered += 1;
        self.numbered
    }
}

/// The clusters a mesh frame lists, each with its priority: its level's, the coarsest highest.
fn listing(mesh: &Mesh) -> Vec<(Handle, u32)> {
    // Levels come finest first, so each later one is coarser.
    let levels = mesh.levels.iter().zip(1..MESH);
    levels
        .flat_map(|(level, priority)| {
            let clusters = level.clusters.iter();
            clusters.map(move |cluster| (cluster.handle, priority))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use tetera2_protocol::Version;
    use tetera2_protocol::data::{ClientFrame, Status};
    use tetera2_protocol::mesh::{ClusterBox, Level, Vertex};
    use tetera2_protocol::scene::{Change, Data, Entity, Material, Operation, Transform};

    use super::*;

    const URL: &str = "ws://127.0.0.1:5000/content/socket";
    const AUTHORIZATION: &str = r#"{"authorization":"Bearer secret"}"#;
    const IDENTITY: Transform = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];

    fn core() -> Core {
        Core::new("http://127.0.0.1:5000", Some("secret")).unwrap()
    }

    fn handle(n: u8) -> Handle {
        Handle::from_bytes([n; Handle::LENGTH])
    }

    fn id(n: u64) -> EntityId {
        EntityId::new(n).unwrap()
    }

    /// Entity `n`, of `kind`, whose data names the mesh frame `mesh`, if any.
    fn entity(n: u64, kind: &str, mesh: Option<u8>) -> Entity {
        let data = mesh.map(|mesh| Data::from([("mesh".to_owned(), handle(mesh))]));
        Entity {
            id: id(n),
            kind: kind.into(),
            transform: IDENTITY,
            material: Material {
                color: [1.0; 3],
                opacity: 1.0,
            },
            data: data.unwrap_or_default(),
        }
    }

    /// A mesh frame whose levels, finest first, list these clusters.
    fn mesh_frame(levels: &[&[u8]]) -> Vec<u8> {
        let levels = levels.iter().zip(0_u8..).map(|(clusters, n)| Level {
            error: f32::from(n),
            clusters: clusters
                .iter()
                .map(|&cluster| ClusterBox {
                    handle: handle(cluster),
                    min: [0.0; 3],
                    max: [1.0; 3],
                })
                .collect(),
        });
        let levels = levels.collect();
        Mesh { levels }.encode().unwrap()
    }

    /// A cluster's frame: a triangle.
    fn cluster_frame() -> Vec<u8> {
        let corners = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let vertices = corners.into_iter();
        let vertices = vertices.flat_map(|corner| Vertex::new(corner, [0.0, 0.0, 1.0]).to_bytes());
        let contents = Contents {
            vertices: vertices.collect(),
            indices: vec![0, 1, 2],
        };
        contents.encode().unwrap()
    }

    /// The socket that `effects` open.
    fn opening(effects: &[Effect]) -> u64 {
        let opens = effects.iter().find_map(|effect| match effect {
            Effect::Open { socket, url } if url == URL => Some(*socket),
            _ => None,
        });
        opens.unwrap_or_else(|| panic!("no socket opens: {effects:?}"))
    }

    fn frames(effects: &[Effect]) -> Vec<ClientFrame> {
        let frames = effects.iter().filter_map(|effect| match effect {
            Effect::Binary { frame, .. } => Some(ClientFrame::decode(frame).unwrap()),
            _ => None,
        });
        frames.collect()
    }

    /// The requests that `effects` send: each id, priority and chunk.
    fn requests(effects: &[Effect]) -> Vec<(u32, u32, Handle)> {
        let requests = frames(effects).into_iter().filter_map(|frame| match frame {
            ClientFrame::Request(request) => Some((request.id, request.priority, request.handle)),
            ClientFrame::Cancel(_) => None,
        });
        requests.collect()
    }

    /// The requests that `effects` cancel.
    fn cancels(effects: &[Effect]) -> Vec<u32> {
        let cancels = frames(effects).into_iter().filter_map(|frame| match frame {
            ClientFrame::Cancel(cancel) => Some(cancel.id),
            ClientFrame::Request(_) => None,
        });
        cancels.collect()
    }

    fn uploads(effects: &[Effect]) -> Vec<Handle> {
        let uploads = effects.iter().filter_map(|effect| match effect {
            Effect::Upload { handle, .. } => Some(*handle),
            _ => None,
        });
        uploads.collect()
    }

    fn releases(effects: &[Effect]) -> Vec<Handle> {
        let releases = effects.iter().filter_map(|effect| match effect {
            Effect::Release { handle } => Some(*handle),
            _ => None,
        });
        releases.collect()
    }

    /// The mesh frames that `effects` give the world.
    fn kept(effects: &[Effect]) -> Vec<Handle> {
        let kept = effects.iter().filter_map(|effect| match effect {
            Effect::Keep { handle, .. } => Some(*handle),
            _ => None,
        });
        kept.collect()
    }

    /// The mesh frames that `effects` take from the world.
    fn let_go(effects: &[Effect]) -> Vec<Handle> {
        let let_go = effects.iter().filter_map(|effect| match effect {
            Effect::LetGo { handle } => Some(*handle),
            _ => None,
        });
        let_go.collect()
    }

    fn errors(effects: &[Effect]) -> Vec<&str> {
        let errors = effects.iter().filter_map(|effect| match effect {
            Effect::Post(FromRenderer::Error { message }) => Some(message.as_str()),
            _ => None,
        });
        errors.collect()
    }

    /// The pause that `effects` wait for.
    fn waiting(effects: &[Effect]) -> u64 {
        let pause = effects.iter().find_map(|effect| match effect {
            Effect::Wait { pause, .. } => Some(*pause),
            _ => None,
        });
        pause.unwrap_or_else(|| panic!("no pause: {effects:?}"))
    }

    /// A fetcher following a scene of the test's own.
    struct Test {
        fetcher: Fetcher,
        scene: Scene,
        version: u64,
        /// The socket the fetcher has, open or opening.
        socket: u64,
    }

    impl Test {
        /// Connected, the socket still opening, and with a device if `device`.
        fn opening(device: bool) -> Test {
            let mut fetcher = Fetcher::default();
            fetcher.device(device);
            let socket = opening(&fetcher.connect(core()));
            Test {
                fetcher,
                scene: Scene::default(),
                version: 0,
                socket,
            }
        }

        /// Connected, the socket open.
        fn new(device: bool) -> Test {
            let mut test = Test::opening(device);
            test.fetcher.opened(test.socket);
            test
        }

        /// Loses the socket, and opens the next once the pause is due: what that asks for.
        fn reconnect(&mut self) -> Vec<Effect> {
            let pause = waiting(&self.fetcher.closed(self.socket, 1006, ""));
            self.socket = opening(&self.fetcher.due(pause));
            self.fetcher.opened(self.socket)
        }

        /// Applies a change of `operations` to the scene, and has the fetcher follow it.
        fn change(&mut self, operations: Vec<Operation>) -> Vec<Effect> {
            self.version += 1;
            let change = Change {
                version: Version::new(self.version).unwrap(),
                session: "s".into(),
                command: format!("c{}", self.version),
                operations,
                job: None,
            };
            assert_eq!(self.scene.apply(&change), Ok(true));
            let applied = self.scene.applied();
            self.fetcher.follow(&self.scene, &applied)
        }

        /// Adds entity `n`, a mesh whose data names the mesh frame `mesh`.
        fn add(&mut self, n: u64, mesh: u8) -> Vec<Effect> {
            let entity = entity(n, "mesh", Some(mesh));
            self.change(vec![Operation::EntityAdded { entity }])
        }

        fn remove(&mut self, n: u64) -> Vec<Effect> {
            self.change(vec![Operation::EntityRemoved { id: id(n) }])
        }

        /// The core answers request `id`, for the chunk `chunk`, with `content`.
        fn answer(&mut self, id: u32, chunk: u8, content: &[u8]) -> Vec<Effect> {
            self.respond(id, chunk, Status::Ok, content)
        }

        fn respond(&mut self, id: u32, chunk: u8, status: Status, content: &[u8]) -> Vec<Effect> {
            let handle = handle(chunk);
            let response = Response {
                id,
                status,
                handle,
                content,
            };
            let frame = response.encode().unwrap();
            self.fetcher.received(self.socket, &frame)
        }
    }

    #[test]
    fn the_token_goes_first_then_what_the_scene_needs() {
        let mut test = Test::opening(true);
        let effects = test.add(1, 10);
        assert!(requests(&effects).is_empty(), "the socket isn't open yet");

        let effects = test.fetcher.opened(test.socket);
        let token = Effect::Text {
            socket: test.socket,
            text: AUTHORIZATION.into(),
        };
        assert_eq!(effects[0], token);
        assert_eq!(requests(&effects), [(1, MESH, handle(10))]);
        assert!(test.fetcher.statistics().connected);
    }

    #[test]
    fn a_mesh_frame_asks_for_its_clusters_the_coarsest_level_first() {
        let mut test = Test::new(true);
        test.add(1, 10);
        let effects = test.answer(1, 10, &mesh_frame(&[&[1, 2], &[3]]));
        let asked = [(2, 1, handle(1)), (3, 1, handle(2)), (4, 2, handle(3))];
        assert_eq!(requests(&effects), asked);
        assert_eq!(test.fetcher.statistics().received, 1);
    }

    #[test]
    fn the_world_has_each_mesh_frame_here_until_nothing_names_it() {
        let mut test = Test::new(true);
        test.add(1, 10);
        test.add(2, 10);
        let frame = mesh_frame(&[&[1]]);

        let effects = test.answer(1, 10, &frame);

        let keep = Effect::Keep {
            handle: handle(10),
            mesh: Mesh::decode(&frame).unwrap(),
        };
        assert_eq!(kept(&effects), [handle(10)]);
        assert!(effects.contains(&keep), "{effects:?}");
        // Another entity that names it shares it.
        assert!(kept(&test.add(3, 10)).is_empty());
        // Until the last of them goes.
        assert!(let_go(&test.remove(1)).is_empty());
        assert!(let_go(&test.remove(2)).is_empty());
        assert_eq!(let_go(&test.remove(3)), [handle(10)]);
        // A lost socket or device keeps it, as the next core's content is the same.
        test.add(4, 10);
        assert!(kept(&test.reconnect()).is_empty());
        let effects = test.fetcher.device(false);
        assert!(let_go(&effects).is_empty() && kept(&effects).is_empty());
    }

    #[test]
    fn clusters_wait_for_a_device_then_go_to_it() {
        let mut test = Test::new(false);
        test.add(1, 10);
        let effects = test.answer(1, 10, &mesh_frame(&[&[1]]));
        assert!(
            requests(&effects).is_empty(),
            "there's no device to upload to"
        );

        assert_eq!(requests(&test.fetcher.device(true)), [(2, 1, handle(1))]);
        let frame = cluster_frame();
        let effects = test.answer(2, 1, &frame);
        let contents = Cluster::decode(&frame).unwrap().contents().unwrap();
        let upload = Effect::Upload {
            handle: handle(1),
            contents,
        };
        assert!(effects.contains(&upload), "{effects:?}");
        assert_eq!(test.fetcher.statistics().on_gpu, 1);
    }

    #[test]
    fn a_chunk_two_entities_share_is_fetched_and_uploaded_once() {
        let mut test = Test::new(true);
        assert_eq!(requests(&test.add(1, 10)).len(), 1);
        // A second entity names the mesh frame while it's asked for.
        assert!(requests(&test.add(2, 10)).is_empty());
        let effects = test.answer(1, 10, &mesh_frame(&[&[1, 2]]));
        assert_eq!(requests(&effects).len(), 2);
        let cluster = cluster_frame();
        let mut uploaded = uploads(&test.answer(2, 1, &cluster));
        uploaded.extend(uploads(&test.answer(3, 2, &cluster)));
        assert_eq!(uploaded, [handle(1), handle(2)]);

        // A third names it once it's here.
        let effects = test.add(3, 10);
        assert!(requests(&effects).is_empty() && uploads(&effects).is_empty());
        // Another mesh frame that lists one of its clusters shares that too.
        test.add(4, 11);
        let effects = test.answer(4, 11, &mesh_frame(&[&[2, 5]]));
        assert_eq!(requests(&effects), [(5, 1, handle(5))]);

        let statistics = test.fetcher.statistics();
        let counts = (statistics.requested, statistics.received, statistics.cached);
        assert_eq!(counts, (5, 4, 3));
        assert_eq!(statistics.on_gpu, 2);
    }

    #[test]
    fn a_cancelled_request_is_never_decoded() {
        let mut test = Test::new(true);
        // The entity goes before its mesh frame comes, which then crosses the cancellation.
        test.add(1, 10);
        assert_eq!(cancels(&test.remove(1)), [1]);
        let effects = test.answer(1, 10, &mesh_frame(&[&[1]]));
        assert!(requests(&effects).is_empty(), "{effects:?}");
        // The core answers another before sending it.
        test.add(2, 11);
        assert_eq!(cancels(&test.remove(2)), [2]);
        test.respond(2, 11, Status::Cancelled, &[]);
        // A cluster's content that crosses its cancellation isn't uploaded.
        test.add(3, 12);
        test.answer(3, 12, &mesh_frame(&[&[1]]));
        assert_eq!(cancels(&test.remove(3)), [4]);
        let effects = test.answer(4, 1, &cluster_frame());
        assert!(uploads(&effects).is_empty(), "{effects:?}");
        // Nor is a mesh frame's that crosses its cancellation given to the world, nor let go.
        test.add(5, 13);
        assert!(let_go(&test.remove(5)).is_empty());
        assert!(kept(&test.answer(5, 13, &mesh_frame(&[&[1]]))).is_empty());

        let statistics = test.fetcher.statistics();
        let counts = (
            statistics.requested,
            statistics.received,
            statistics.cancelled,
        );
        assert_eq!(counts, (5, 1, 4));
        assert_eq!((statistics.in_flight, statistics.on_gpu), (0, 0));
    }

    #[test]
    fn a_chunk_needed_again_after_its_cancellation_is_asked_for_again() {
        let mut test = Test::new(true);
        test.add(1, 10);
        test.remove(1);
        assert_eq!(requests(&test.add(2, 10)), [(2, MESH, handle(10))]);
        // The cancelled request's content is passed over, and the new one's decoded.
        let frame = mesh_frame(&[&[1]]);
        assert!(requests(&test.answer(1, 10, &frame)).is_empty());
        assert_eq!(requests(&test.answer(2, 10, &frame)), [(3, 1, handle(1))]);
    }

    #[test]
    fn what_no_entity_needs_is_let_go() {
        let mut test = Test::new(true);
        test.add(1, 10);
        test.answer(1, 10, &mesh_frame(&[&[1, 2]]));
        test.answer(2, 1, &cluster_frame());

        // The entity's mesh is replaced: the new one is asked for, and the old one's clusters go,
        // the one here released and the one asked for cancelled.
        let data = Data::from([("mesh".to_owned(), handle(11))]);
        let effects = test.change(vec![Operation::DataChanged { id: id(1), data }]);
        assert_eq!(requests(&effects), [(4, MESH, handle(11))]);
        assert_eq!(cancels(&effects), [3]);
        assert_eq!(releases(&effects), [handle(1)]);
        // Then the entity goes, and its mesh with it.
        assert_eq!(cancels(&test.remove(1)), [4]);
        let statistics = test.fetcher.statistics();
        assert_eq!((statistics.on_gpu, statistics.cancelled), (0, 2));
    }

    #[test]
    fn entities_that_arent_meshes_need_nothing() {
        let mut test = Test::new(true);
        let effects = test.change(vec![
            Operation::EntityAdded {
                entity: entity(1, "marker", Some(10)),
            },
            Operation::EntityAdded {
                entity: entity(2, "mesh", None),
            },
        ]);
        assert!(requests(&effects).is_empty(), "{effects:?}");
    }

    #[test]
    fn a_lost_socket_asks_again_on_the_next_after_a_pause() {
        let mut test = Test::new(true);
        test.add(1, 10);
        test.answer(1, 10, &mesh_frame(&[&[1, 2]]));
        test.answer(2, 1, &cluster_frame());

        let effects = test.fetcher.closed(test.socket, 1006, "");
        let waits = Effect::Wait {
            pause: waiting(&effects),
            after: pause_after(0),
        };
        assert_eq!(effects[0], waits);
        let statistics = test.fetcher.statistics();
        assert_eq!((statistics.connected, statistics.in_flight), (false, 0));
        // Again, while the core doesn't answer: a longer pause.
        let socket = opening(&test.fetcher.due(waiting(&effects)));
        let effects = test.fetcher.closed(socket, 1006, "");
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::Wait { after, .. } if *after == pause_after(1)
        )));
        test.socket = opening(&test.fetcher.due(waiting(&effects)));

        // What isn't here is asked for again, by the new socket's ids: the token first.
        let effects = test.fetcher.opened(test.socket);
        assert!(matches!(effects[0], Effect::Text { .. }));
        assert_eq!(requests(&effects), [(1, 1, handle(2))]);
    }

    #[test]
    fn a_socket_the_core_closes_with_1008_is_a_refusal_until_the_next_connect() {
        let mut test = Test::new(true);
        let effects = test.fetcher.closed(test.socket, 1008, "unauthorized");
        assert_eq!(
            errors(&effects),
            ["The core refused the data socket and closed it (1008, unauthorized)"]
        );
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::Wait { .. }))
        );
        test.add(1, 10);
        let effects = test.fetcher.connect(core());
        test.socket = opening(&effects);
        assert_eq!(
            requests(&test.fetcher.opened(test.socket)),
            [(1, MESH, handle(10))]
        );
    }

    #[test]
    fn a_response_to_nothing_or_a_frame_that_cant_be_read_closes_the_socket() {
        let mut test = Test::new(true);
        test.add(1, 10);
        for case in 0..3 {
            let broken = match case {
                0 => test.respond(7, 10, Status::NotFound, &[]),
                // Its handle isn't its request's.
                1 => test.respond(1, 11, Status::NotFound, &[]),
                _ => test.fetcher.received(test.socket, b"not a frame"),
            };
            let close = Effect::Close {
                socket: test.socket,
            };
            assert_eq!(broken[0], close, "{broken:?}");
            assert_eq!(errors(&broken).len(), 1, "{broken:?}");
            // Opened again after a pause, it asks again.
            test.socket = opening(&test.fetcher.due(waiting(&broken)));
            let asked = requests(&test.fetcher.opened(test.socket));
            assert_eq!(asked, [(1, MESH, handle(10))]);
        }
    }

    #[test]
    fn content_that_cant_be_had_is_an_error_until_the_next_socket() {
        let mut test = Test::new(true);
        test.add(1, 10);
        let effects = test.respond(1, 10, Status::NotFound, &[]);
        assert_eq!(errors(&effects).len(), 1, "{effects:?}");
        // On this socket, it isn't asked for again.
        assert!(requests(&test.add(2, 10)).is_empty());
        // Content that isn't a mesh frame, or a cluster, is no better.
        test.add(3, 11);
        let effects = test.answer(2, 11, b"not a mesh");
        assert!(
            errors(&effects)[0].contains("it isn't a mesh"),
            "{effects:?}"
        );

        assert_eq!(
            requests(&test.reconnect()),
            [(1, MESH, handle(10)), (2, MESH, handle(11))]
        );
    }

    #[test]
    fn a_lost_device_takes_its_clusters_and_the_next_one_fetches_them_again() {
        let mut test = Test::new(true);
        test.add(1, 10);
        test.answer(1, 10, &mesh_frame(&[&[1, 2]]));
        test.answer(2, 1, &cluster_frame());

        let effects = test.fetcher.device(false);
        assert_eq!(cancels(&effects), [3]);
        assert!(
            releases(&effects).is_empty(),
            "the cache went with its device"
        );
        assert_eq!(test.fetcher.statistics().on_gpu, 0);
        let effects = test.fetcher.device(true);
        assert_eq!(requests(&effects), [(4, 1, handle(1)), (5, 1, handle(2))]);
        // The cancelled request's content is passed over.
        assert!(uploads(&test.answer(3, 2, &cluster_frame())).is_empty());
        assert_eq!(uploads(&test.answer(4, 1, &cluster_frame())), [handle(1)]);
    }

    #[test]
    fn the_events_of_a_socket_given_up_are_ignored() {
        let mut test = Test::new(true);
        let old = test.socket;
        let effects = test.fetcher.connect(core());
        assert_eq!(effects[0], Effect::Close { socket: old });
        let new = opening(&effects);
        assert!(test.fetcher.opened(old).is_empty());
        assert!(test.fetcher.closed(old, 1006, "").is_empty());
        test.fetcher.opened(new);

        let effects = test.fetcher.stop();
        assert_eq!(effects[0], Effect::Close { socket: new });
        assert!(!test.fetcher.statistics().connected);
        assert!(test.fetcher.closed(new, 1000, "").is_empty());
        assert!(test.fetcher.due(1).is_empty());
    }
}
