//! The subscription to the core's scene, without its platform (tetera2's ADR-0002, decision 4;
//! tetera2-protocol's `docs/protocol.md`, The subscription). `socket.rs` does what it asks for, opens
//! and closes the socket, sends, fetches and waits, and tells it what happened, so its tests run
//! natively, as the lifecycle's do.
//!
//! - **A socket opens, then the token goes first, if there is one,** as a browser must send it:
//!   `{"authorization": "Bearer …"}`. Then one `subscribe` to the scene, since the last version
//!   applied, or with none for a snapshot: after a connect, and once the scene can't be trusted.
//! - **A snapshot is fetched,** at `/data/{handle}` with the token, and the changes that come
//!   meanwhile wait for it. It rebuilds the scene, then the changes after it are applied.
//! - **Each change goes through the scene's version check** ([`Scene::apply`]): one already
//!   applied is passed over. One the scene disagrees with means that the scene can't be trusted.
//! - **A lost socket is subscribed again after a pause,** since the last version applied: a
//!   quarter of a second, doubling up to five while the core doesn't answer. `resync` is
//!   subscribed again at once.
//! - **An `error` from the core, or a socket it closes with 1008, is a refusal,** such as another
//!   protocol or a wrong token: nothing is tried again until the next connect.
//! - **What the core sends that isn't the subscription's** is an error too, but the socket is
//!   tried again after a pause, for a snapshot.
//! - **Each socket, fetch and pause has a number,** so that the events of one given up are
//!   ignored.

use std::time::Duration;

use tetera2_protocol::scene::Change;
use tetera2_protocol::subscription::{ClientMessage, PROTOCOL, ServerMessage, Snapshot, Topic};
use tetera2_protocol::{Handle, Version};
use tetera2_render::Scene;

use crate::messages::FromRenderer;

/// The first pause after a lost socket.
const FIRST_PAUSE: Duration = Duration::from_millis(250);

/// The longest pause.
const LONGEST_PAUSE: Duration = Duration::from_secs(5);

/// The code with which the core closes a socket it refuses.
pub(crate) const REFUSED: u16 = 1008;

/// The pause before a socket lost `pauses` times in a row since the core last answered is opened
/// again: a quarter of a second, doubling up to five. The data socket's too.
pub(crate) fn pause_after(pauses: u32) -> Duration {
    FIRST_PAUSE
        .saturating_mul(1 << pauses.min(8))
        .min(LONGEST_PAUSE)
}

/// The first version, before anything is applied.
const ZERO: Version = match Version::new(0) {
    Ok(zero) => zero,
    Err(_) => unreachable!(),
};

/// A core to follow: where it is, and the token its sessions need, if it asks for one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Core {
    /// `http://` or `https://`, its host, and any path, without a `/` after it.
    endpoint: String,
    token: Option<String>,
}

impl Core {
    /// The core at `endpoint`, such as `http://127.0.0.1:5000`, with `token` if it isn't empty.
    pub fn new(endpoint: &str, token: Option<&str>) -> Result<Core, String> {
        let endpoint = endpoint.strip_suffix('/').unwrap_or(endpoint);
        let after = endpoint
            .strip_prefix("http://")
            .or_else(|| endpoint.strip_prefix("https://"));
        let plain = |text: &str| text.chars().all(|c| c.is_ascii_graphic());
        if !after
            .is_some_and(|after| !after.is_empty() && plain(after) && !after.contains(['?', '#']))
        {
            return Err(format!(
                "The core's endpoint isn't an http:// or https:// address without a query: {endpoint:?}"
            ));
        }
        let token = token.filter(|token| !token.is_empty());
        if token.is_some_and(|token| !plain(token)) {
            return Err("The core's token has a space or a character that isn't ASCII".into());
        }
        Ok(Core {
            endpoint: endpoint.to_owned(),
            token: token.map(str::to_owned),
        })
    }

    /// The subscription's WebSocket.
    fn socket(&self) -> String {
        self.websocket("/subscription/socket")
    }

    /// The data socket, on which content is fetched by its handle (`fetcher.rs`).
    pub(crate) fn content_socket(&self) -> String {
        self.websocket("/content/socket")
    }

    /// The first message on either socket, if the core asks for a token: the token, as teta-wot
    /// takes it from a browser.
    pub(crate) fn authorization(&self) -> Option<String> {
        let token = self.token.as_ref()?;
        Some(serde_json::json!({ "authorization": format!("Bearer {token}") }).to_string())
    }

    /// The WebSocket at `path`.
    fn websocket(&self, path: &str) -> String {
        let socket = match self.endpoint.strip_prefix("https") {
            Some(after) => format!("wss{after}"),
            None => format!("ws{}", &self.endpoint["http".len()..]),
        };
        socket + path
    }

    /// Where content is fetched by its handle.
    fn data(&self, handle: &Handle) -> String {
        format!("{}/data/{handle}", self.endpoint)
    }
}

/// What the subscription asks the worker to do.
#[derive(Debug, PartialEq)]
pub enum Effect {
    /// Opens a WebSocket to `url`, whose events come back with its number.
    Open { socket: u64, url: String },
    /// Sends a text message on the socket.
    Send { socket: u64, text: String },
    /// Closes the socket. Its events from then on are ignored.
    Close { socket: u64 },
    /// Fetches `url`, with the token as a bearer token if there is one. The answer comes back
    /// with the fetch's number: the bytes of a `200`, or why there are none.
    Fetch {
        fetch: u64,
        url: String,
        token: Option<String>,
    },
    /// Calls [`Subscription::due`] with the pause's number once `after` has passed.
    Wait { pause: u64, after: Duration },
    /// Tells the page.
    Post(FromRenderer),
}

/// Where the subscription is.
#[derive(Debug)]
enum State {
    /// Following nothing: no core yet, a refusal, or a stop.
    Idle,
    /// The socket is opening.
    Opening { socket: u64 },
    /// `subscribe` is sent: the first answer is awaited.
    Subscribed { socket: u64 },
    /// A snapshot is being fetched; the changes that come meanwhile wait for it.
    Fetching {
        socket: u64,
        fetch: u64,
        version: Version,
        waiting: Vec<Change>,
        /// Whether it's the subscription's first answer.
        first: bool,
    },
    /// Each change is applied as it comes.
    Following { socket: u64 },
    /// The socket was lost: it's opened again once the pause is due.
    Pausing { pause: u64 },
}

/// The worker's subscription to a core's scene, and the scene.
#[derive(Debug)]
pub struct Subscription {
    core: Option<Core>,
    scene: Scene,
    state: State,
    /// Whether the next `subscribe` asks for a snapshot: after a connect, and once the scene
    /// can't be trusted. Cleared by the snapshot.
    fresh: bool,
    /// The last number given to a socket, a fetch or a pause.
    numbered: u64,
    /// Pauses since the core last answered: the next one's length.
    pauses: u32,
}

impl Default for Subscription {
    fn default() -> Self {
        Subscription {
            core: None,
            scene: Scene::default(),
            state: State::Idle,
            fresh: true,
            numbered: 0,
            pauses: 0,
        }
    }
}

impl Subscription {
    /// The scene, as last applied, whose meshes the chunk fetcher fetches.
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// Follows `core`'s scene, from a snapshot, in place of the core it followed. The scene is
    /// kept until the snapshot rebuilds it.
    pub fn connect(&mut self, core: Core) -> Vec<Effect> {
        let mut effects = self.leave();
        self.core = Some(core);
        self.fresh = true;
        self.pauses = 0;
        effects.extend(self.open());
        effects
    }

    /// Stops following the core.
    pub fn stop(&mut self) -> Vec<Effect> {
        self.core = None;
        self.leave()
    }

    /// The socket has opened: the token goes first, then `subscribe`.
    pub fn opened(&mut self, socket: u64) -> Vec<Effect> {
        let (State::Opening { socket: opening }, Some(core)) = (&self.state, &self.core) else {
            return vec![];
        };
        if *opening != socket {
            return vec![];
        }
        let mut effects = Vec::new();
        if let Some(text) = core.authorization() {
            effects.push(Effect::Send { socket, text });
        }
        let subscribe = ClientMessage::Subscribe {
            topic: Topic::Scene,
            since: self.since(),
            protocol: PROTOCOL.into(),
        };
        let text = serde_json::to_string(&subscribe).expect("a subscribe is always JSON");
        effects.push(Effect::Send { socket, text });
        self.state = State::Subscribed { socket };
        effects
    }

    /// A message from the core on `socket`.
    pub fn received(&mut self, socket: u64, text: &str) -> Vec<Effect> {
        if self.socket() != Some(socket) {
            return vec![];
        }
        let message = match serde_json::from_str::<ServerMessage>(text) {
            Ok(message) => message,
            Err(e) => {
                return self.distrust(format!("The core sent what isn't its subscription's: {e}"));
            }
        };
        match message {
            ServerMessage::Changes { changes } => self.changes(changes),
            ServerMessage::Snapshot { version, handle } => self.snapshot(socket, version, &handle),
            ServerMessage::Resync => {
                let mut effects = self.leave();
                effects.extend(self.open());
                effects
            }
            ServerMessage::Error { code, message, .. } => {
                let mut effects = vec![Effect::Post(FromRenderer::Error {
                    message: format!("The core refused the subscription, {code}: {message}"),
                })];
                effects.extend(self.leave());
                effects
            }
        }
    }

    /// The fetch of a snapshot has ended: its bytes, or why there are none.
    pub fn fetched(&mut self, fetch: u64, fetched: Result<Vec<u8>, String>) -> Vec<Effect> {
        let State::Fetching {
            fetch: fetching,
            version,
            ..
        } = &self.state
        else {
            return vec![];
        };
        if *fetching != fetch {
            return vec![];
        }
        let version = *version;
        let snapshot = match fetched {
            Ok(bytes) => match read_snapshot(&bytes, version) {
                Ok(snapshot) => snapshot,
                Err(why) => return self.distrust(why),
            },
            Err(why) => {
                let message = format!("The scene's snapshot couldn't be fetched: {why}");
                return self.lose(message);
            }
        };
        let State::Fetching {
            socket,
            waiting,
            first,
            ..
        } = std::mem::replace(&mut self.state, State::Idle)
        else {
            unreachable!("the state was matched above");
        };
        self.state = State::Following { socket };
        self.scene.rebuild(snapshot);
        self.fresh = false;
        let mut effects = Vec::new();
        if first {
            self.pauses = 0;
            effects.push(Effect::Post(FromRenderer::Following {
                version,
                snapshot: true,
            }));
        }
        effects.extend(self.apply(waiting, true));
        effects
    }

    /// The socket has closed, with `code` and `reason`, or was lost.
    pub fn closed(&mut self, socket: u64, code: u16, reason: &str) -> Vec<Effect> {
        if self.socket() != Some(socket) {
            return vec![];
        }
        let reason = if reason.is_empty() {
            code.to_string()
        } else {
            format!("{code}, {reason}")
        };
        if code == REFUSED {
            self.state = State::Idle;
            let message = format!("The core refused the subscription and closed it ({reason})");
            return vec![Effect::Post(FromRenderer::Error { message })];
        }
        self.state = State::Idle;
        self.pause(FromRenderer::ConnectionLost {
            message: format!("The socket to the core closed ({reason})"),
        })
    }

    /// A pause has ended: the socket is opened again.
    pub fn due(&mut self, pause: u64) -> Vec<Effect> {
        match self.state {
            State::Pausing { pause: pausing } if pausing == pause => self.open(),
            _ => vec![],
        }
    }

    /// The first answer, or the next batch: applied, or held for a snapshot being fetched.
    fn changes(&mut self, changes: Vec<Change>) -> Vec<Effect> {
        match &mut self.state {
            State::Fetching { waiting, .. } => {
                waiting.extend(changes);
                vec![]
            }
            State::Subscribed { socket } if !self.fresh => {
                let socket = *socket;
                self.state = State::Following { socket };
                self.pauses = 0;
                let following = FromRenderer::Following {
                    version: self.version(),
                    snapshot: false,
                };
                let mut effects = vec![Effect::Post(following)];
                effects.extend(self.apply(changes, false));
                effects
            }
            State::Following { .. } => self.apply(changes, false),
            _ => {
                self.distrust("The core answered a subscription for a snapshot with changes".into())
            }
        }
    }

    /// The first answer, or a later one: a snapshot to fetch.
    fn snapshot(&mut self, socket: u64, version: Version, handle: &Handle) -> Vec<Effect> {
        let Some(core) = &self.core else {
            return vec![];
        };
        let url = core.data(handle);
        let token = core.token.clone();
        let (waiting, first) = match std::mem::replace(&mut self.state, State::Idle) {
            State::Fetching { waiting, first, .. } => (waiting, first),
            State::Subscribed { .. } => (Vec::new(), true),
            _ => (Vec::new(), false),
        };
        let fetch = self.number();
        self.state = State::Fetching {
            socket,
            fetch,
            version,
            waiting,
            first,
        };
        vec![Effect::Fetch { fetch, url, token }]
    }

    /// Applies `changes`, in order, each after the version check, and says what they did. One
    /// the scene disagrees with ends the socket, for a snapshot.
    fn apply(&mut self, changes: Vec<Change>, rebuilt: bool) -> Vec<Effect> {
        let before = self.scene.version();
        let mut disagreement = None;
        for change in &changes {
            if let Err(why) = self.scene.apply(change) {
                disagreement = Some(why);
                break;
            }
        }
        let mut effects = Vec::new();
        let applied = self.scene.applied();
        if rebuilt || before != self.scene.version() || !applied.is_empty() {
            effects.push(Effect::Post(FromRenderer::Scene {
                version: self.version(),
                entities: self.scene.len(),
                applied,
            }));
        }
        if let Some(why) = disagreement {
            effects.extend(self.distrust(format!("The scene disagrees with the core: {why}")));
        }
        effects
    }

    /// The scene can't be trusted, or what the core sent can't be read: says so, and subscribes
    /// again after a pause, for a snapshot.
    fn distrust(&mut self, message: String) -> Vec<Effect> {
        self.fresh = true;
        let mut effects = self.leave();
        effects.extend(self.pause(FromRenderer::Error { message }));
        effects
    }

    /// The socket is given up, to be tried again after a pause.
    fn lose(&mut self, message: String) -> Vec<Effect> {
        let mut effects = self.leave();
        effects.extend(self.pause(FromRenderer::ConnectionLost { message }));
        effects
    }

    /// Tells the page `why`, and waits before the socket is opened again: longer each time the
    /// core doesn't answer.
    fn pause(&mut self, why: FromRenderer) -> Vec<Effect> {
        let after = pause_after(self.pauses);
        self.pauses = self.pauses.saturating_add(1);
        let pause = self.number();
        self.state = State::Pausing { pause };
        vec![Effect::Post(why), Effect::Wait { pause, after }]
    }

    /// Opens a socket to the core, saying since when it will subscribe.
    fn open(&mut self) -> Vec<Effect> {
        let Some(url) = self.core.as_ref().map(Core::socket) else {
            return vec![];
        };
        let socket = self.number();
        self.state = State::Opening { socket };
        vec![
            Effect::Post(FromRenderer::Connecting {
                since: self.since(),
            }),
            Effect::Open { socket, url },
        ]
    }

    /// Closes the socket, if there is one, and follows nothing.
    fn leave(&mut self) -> Vec<Effect> {
        let socket = self.socket();
        self.state = State::Idle;
        socket
            .map(|socket| vec![Effect::Close { socket }])
            .unwrap_or_default()
    }

    /// The socket the subscription is on, if there is one.
    fn socket(&self) -> Option<u64> {
        match self.state {
            State::Opening { socket }
            | State::Subscribed { socket }
            | State::Fetching { socket, .. }
            | State::Following { socket } => Some(socket),
            State::Idle | State::Pausing { .. } => None,
        }
    }

    /// The version to subscribe since: none for a snapshot.
    fn since(&self) -> Option<Version> {
        if self.fresh {
            None
        } else {
            self.scene.version()
        }
    }

    /// The scene's version: 0 before anything is applied, which nothing posted ever is.
    fn version(&self) -> Version {
        self.scene.version().unwrap_or(ZERO)
    }

    /// The next number, for a socket, a fetch or a pause.
    fn number(&mut self) -> u64 {
        self.numbered += 1;
        self.numbered
    }
}

/// Reads a snapshot's content, which must be the scene's at `version`.
fn read_snapshot(bytes: &[u8], version: Version) -> Result<Snapshot, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|e| format!("The scene's snapshot isn't UTF-8 text: {e}"))?;
    let snapshot: Snapshot = serde_json::from_str(text)
        .map_err(|e| format!("The scene's snapshot isn't a snapshot: {e}"))?;
    if snapshot.topic != Topic::Scene || snapshot.version != version {
        return Err(format!(
            "The snapshot is the {:?} at version {}, not the scene at version {version}",
            snapshot.topic, snapshot.version
        ));
    }
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tetera2_protocol::EntityId;
    use tetera2_render::Applied;

    use super::*;

    const ENDPOINT: &str = "http://127.0.0.1:5000";
    const SOCKET: &str = "ws://127.0.0.1:5000/subscription/socket";
    const HANDLE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn core(token: Option<&str>) -> Core {
        Core::new(ENDPOINT, token).unwrap()
    }

    fn version(n: u64) -> Version {
        Version::new(n).unwrap()
    }

    fn id(n: u64) -> EntityId {
        EntityId::new(n).unwrap()
    }

    fn entity(n: u64) -> serde_json::Value {
        json!({
            "id": n, "kind": "mesh",
            "transform": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1],
            "material": { "color": [1, 1, 1], "opacity": 1 },
            "data": {},
        })
    }

    fn added(v: u64, n: u64) -> serde_json::Value {
        json!({
            "version": v, "session": "s", "command": format!("c{v}"),
            "operations": [{ "op": "entity-added", "entity": entity(n) }],
        })
    }

    fn removed(v: u64, n: u64) -> serde_json::Value {
        json!({
            "version": v, "session": "s", "command": format!("c{v}"),
            "operations": [{ "op": "entity-removed", "id": n }],
        })
    }

    fn changes(changes: &[serde_json::Value]) -> String {
        json!({ "type": "changes", "changes": changes }).to_string()
    }

    fn snapshot_message(v: u64) -> String {
        json!({ "type": "snapshot", "version": v, "handle": HANDLE }).to_string()
    }

    fn snapshot(v: u64, entities: &[u64]) -> Vec<u8> {
        let entities: Vec<_> = entities.iter().map(|&n| entity(n)).collect();
        json!({ "topic": "scene", "version": v, "entities": entities })
            .to_string()
            .into_bytes()
    }

    fn connecting(since: Option<u64>) -> Effect {
        Effect::Post(FromRenderer::Connecting {
            since: since.map(version),
        })
    }

    fn open(socket: u64) -> Effect {
        let url = SOCKET.into();
        Effect::Open { socket, url }
    }

    fn follows(v: u64, snapshot: bool) -> Effect {
        let version = version(v);
        Effect::Post(FromRenderer::Following { version, snapshot })
    }

    fn lost(message: &str) -> Effect {
        let message = message.into();
        Effect::Post(FromRenderer::ConnectionLost { message })
    }

    fn subscribe(socket: u64, since: Option<u64>) -> Effect {
        let mut text = json!({ "type": "subscribe", "topic": "scene", "protocol": "0.1" });
        if let Some(since) = since {
            text["since"] = since.into();
        }
        let text = serde_json::from_value::<ClientMessage>(text).unwrap();
        Effect::Send {
            socket,
            text: serde_json::to_string(&text).unwrap(),
        }
    }

    fn scene(v: u64, entities: usize, applied: Applied) -> Effect {
        Effect::Post(FromRenderer::Scene {
            version: version(v),
            entities,
            applied,
        })
    }

    fn added_ids(ids: &[u64]) -> Applied {
        Applied {
            added: ids.iter().map(|&n| (id(n), "mesh".to_owned())).collect(),
            ..Applied::default()
        }
    }

    /// The pause a list of effects asks for, as `(number, length)`.
    fn wait(effects: &[Effect]) -> (u64, Duration) {
        effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Wait { pause, after } => Some((*pause, *after)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no pause in {effects:?}"))
    }

    fn has_error(effects: &[Effect], says: &str) -> bool {
        effects.iter().any(|effect| {
            matches!(effect, Effect::Post(FromRenderer::Error { message }) if message.contains(says))
        })
    }

    /// A subscription following a core with no token at version `v`, with entities `entities`,
    /// on socket 1.
    fn following(v: u64, entities: &[u64]) -> Subscription {
        let mut subscription = Subscription::default();
        subscription.connect(core(None));
        subscription.opened(1);
        subscription.received(1, &snapshot_message(v));
        subscription.fetched(2, Ok(snapshot(v, entities)));
        assert!(matches!(subscription.state, State::Following { socket: 1 }));
        subscription
    }

    #[test]
    fn a_core_is_its_endpoint_and_its_token() {
        let plain = Core::new("http://127.0.0.1:5000/", Some("")).unwrap();
        assert_eq!(
            plain,
            core(None),
            "a / at the end, and an empty token, are nothing"
        );
        assert_eq!(plain.socket(), SOCKET);
        let handle: Handle = HANDLE.parse().unwrap();
        assert_eq!(plain.data(&handle), format!("{ENDPOINT}/data/{HANDLE}"));
        let secure = Core::new("https://lab-pc.local/tetera2", Some("abc")).unwrap();
        assert_eq!(
            secure.socket(),
            "wss://lab-pc.local/tetera2/subscription/socket"
        );
        assert_eq!(secure.token.as_deref(), Some("abc"));

        for refused in [
            "127.0.0.1:5000",
            "ftp://h",
            "http://",
            "http://h/?a",
            "http://h p",
        ] {
            let error = Core::new(refused, None).unwrap_err();
            assert!(error.starts_with("The core's endpoint isn't"), "{refused}");
        }
        assert!(Core::new(ENDPOINT, Some("a b")).is_err());
        assert!(Core::new(ENDPOINT, Some("é")).is_err());
    }

    #[test]
    fn a_fresh_subscription_takes_a_snapshot_with_its_token() {
        let mut subscription = Subscription::default();
        let effects = subscription.connect(core(Some("t0k3n")));
        assert_eq!(effects, [connecting(None), open(1)]);

        let text = r#"{"authorization":"Bearer t0k3n"}"#.into();
        let token = Effect::Send { socket: 1, text };
        assert_eq!(subscription.opened(1), [token, subscribe(1, None)]);

        let (url, token) = (format!("{ENDPOINT}/data/{HANDLE}"), Some("t0k3n".into()));
        let fetch = Effect::Fetch {
            fetch: 2,
            url,
            token,
        };
        assert_eq!(subscription.received(1, &snapshot_message(4)), [fetch]);

        let effects = subscription.fetched(2, Ok(snapshot(4, &[1, 2])));
        assert_eq!(effects, [follows(4, true), scene(4, 2, added_ids(&[1, 2]))]);
    }

    #[test]
    fn without_a_token_the_first_message_is_the_subscribe() {
        let mut subscription = Subscription::default();
        subscription.connect(core(None));
        assert_eq!(subscription.opened(1), [subscribe(1, None)]);
    }

    #[test]
    fn changes_that_come_while_the_snapshot_is_fetched_wait_for_it() {
        let mut subscription = Subscription::default();
        subscription.connect(core(None));
        subscription.opened(1);
        subscription.received(1, &snapshot_message(5));

        // The first is in the snapshot already.
        let early = changes(&[added(5, 1), added(6, 2)]);
        assert_eq!(subscription.received(1, &early), []);
        assert_eq!(subscription.received(1, &changes(&[added(7, 3)])), []);

        let effects = subscription.fetched(2, Ok(snapshot(5, &[1])));
        assert_eq!(effects[1], scene(7, 3, added_ids(&[1, 2, 3])));
        assert_eq!(subscription.scene().version(), Some(version(7)));
    }

    #[test]
    fn a_change_is_applied_once_in_version_order() {
        let mut subscription = following(5, &[1]);

        let batch = changes(&[added(4, 7), removed(5, 1), added(6, 2)]);
        assert_eq!(
            subscription.received(1, &batch),
            [scene(6, 2, added_ids(&[2]))]
        );
        assert_eq!(subscription.received(1, &changes(&[added(6, 2)])), []);
        let entities: Vec<u64> = subscription
            .scene()
            .entities()
            .map(|e| e.id.get())
            .collect();
        assert_eq!(entities, [1, 2]);
    }

    #[test]
    fn a_change_that_moves_only_the_version_is_said_too() {
        // Such as a job's start, which changes no entity.
        let mut subscription = following(5, &[]);
        let start = json!({
            "version": 6, "session": "s", "command": "c6", "operations": [],
            "job": { "id": 1, "status": "running" },
        });
        assert_eq!(
            subscription.received(1, &changes(&[start])),
            [scene(6, 0, Applied::default())]
        );
    }

    #[test]
    fn a_lost_socket_is_subscribed_again_since_the_last_version_applied() {
        let mut subscription = following(5, &[1]);
        subscription.received(1, &changes(&[added(7, 2)]));

        let effects = subscription.closed(1, 1006, "");
        assert_eq!(effects[0], lost("The socket to the core closed (1006)"));
        let (pause, after) = wait(&effects);
        assert_eq!(after, FIRST_PAUSE);
        assert_eq!(subscription.due(pause), [connecting(Some(7)), open(4)]);
        assert_eq!(subscription.opened(4), [subscribe(4, Some(7))]);
        // Up to date: resumed, with nothing to apply.
        let effects = subscription.received(4, &changes(&[]));
        assert_eq!(effects, [follows(7, false)]);
        assert_eq!(subscription.received(4, &changes(&[added(8, 3)])).len(), 1);
    }

    #[test]
    fn the_pause_doubles_up_to_five_seconds_until_the_core_answers() {
        let mut subscription = following(5, &[1]);
        let mut socket = 1;
        let mut pauses = Vec::new();
        for _ in 0..7 {
            let (pause, after) = wait(&subscription.closed(socket, 1006, ""));
            pauses.push(after.as_millis());
            let Effect::Open { socket: opened, .. } = &subscription.due(pause)[1] else {
                panic!("no socket opened");
            };
            socket = *opened;
        }
        assert_eq!(pauses, [250, 500, 1000, 2000, 4000, 5000, 5000]);

        // Once it answers, the pauses start again from the first.
        subscription.opened(socket);
        subscription.received(socket, &changes(&[]));
        let (_, after) = wait(&subscription.closed(socket, 1001, "the core is stopping"));
        assert_eq!(after, FIRST_PAUSE);
    }

    #[test]
    fn resync_subscribes_again_at_once() {
        let mut subscription = following(5, &[1]);
        let effects = subscription.received(1, r#"{"type":"resync"}"#);
        assert_eq!(
            effects,
            [Effect::Close { socket: 1 }, connecting(Some(5)), open(3)]
        );
        // The core's close of the old socket comes after: it's ignored.
        assert_eq!(subscription.closed(1, 1000, "resync"), []);
    }

    #[test]
    fn a_resync_to_a_version_no_longer_retained_rebuilds_the_scene() {
        let mut subscription = following(5, &[1, 2]);
        subscription.received(1, r#"{"type":"resync"}"#);
        subscription.opened(3);

        assert_eq!(subscription.received(3, &snapshot_message(1200)).len(), 1);
        let effects = subscription.fetched(4, Ok(snapshot(1200, &[2, 3])));
        let rebuilt = Applied {
            added: vec![(id(3), "mesh".into())],
            removed: vec![id(1)],
            changed: vec![],
        };
        assert_eq!(effects[1], scene(1200, 2, rebuilt));
    }

    #[test]
    fn a_refusal_stops_the_subscription_until_the_next_connect() {
        let mut subscription = following(5, &[1]);
        let error = json!({
            "type": "error", "code": "unsupported-protocol", "message": "this core speaks 0.2",
            "supported": ["0.2"],
        });
        let effects = subscription.received(1, &error.to_string());
        let says = "refused the subscription, unsupported-protocol: this core speaks 0.2";
        assert!(has_error(&effects, says));
        assert_eq!(effects.last(), Some(&Effect::Close { socket: 1 }));
        assert_eq!(
            subscription.closed(1, 1008, "refused"),
            [],
            "already given up"
        );

        // A wrong token: the core closes the socket.
        subscription.connect(core(Some("wrong")));
        subscription.opened(3);
        let effects = subscription.closed(3, 1008, "");
        assert!(has_error(
            &effects,
            "refused the subscription and closed it (1008)"
        ));
        assert!(!effects.iter().any(|e| matches!(e, Effect::Wait { .. })));
    }

    #[test]
    fn a_change_the_scene_disagrees_with_is_followed_by_a_snapshot() {
        let mut subscription = following(5, &[1]);
        let effects = subscription.received(1, &changes(&[added(6, 2), removed(7, 9)]));

        // What was applied is said; then the socket is given up.
        assert_eq!(effects[0], scene(6, 2, added_ids(&[2])));
        assert!(has_error(
            &effects,
            "names entity 9, which the scene hasn't"
        ));
        assert!(effects.contains(&Effect::Close { socket: 1 }));
        let (pause, _) = wait(&effects);
        assert_eq!(subscription.due(pause)[0], connecting(None));
    }

    #[test]
    fn what_cant_be_read_is_followed_by_a_snapshot() {
        for unread in [
            "not JSON",
            r#"{"type":"changes","changes":[{"version":6}]}"#,
            r#"{"type":"unsubscribed"}"#,
        ] {
            let mut subscription = following(5, &[1]);
            let effects = subscription.received(1, unread);
            assert!(has_error(&effects, "isn't its subscription's"), "{unread}");
            let (pause, _) = wait(&effects);
            assert_eq!(subscription.due(pause)[0], connecting(None), "{unread}");
        }
    }

    #[test]
    fn a_snapshot_that_isnt_the_scenes_at_its_version_is_refused() {
        let doc = json!({ "topic": "doc", "version": 4, "entities": [] }).to_string();
        for (bytes, says) in [
            (snapshot(3, &[]), "not the scene at version 4"),
            (doc.into_bytes(), "not the scene at version 4"),
            (b"{\"topic\":".to_vec(), "isn't a snapshot"),
            (vec![0xff], "isn't UTF-8"),
        ] {
            let mut subscription = Subscription::default();
            subscription.connect(core(None));
            subscription.opened(1);
            subscription.received(1, &snapshot_message(4));
            let effects = subscription.fetched(2, Ok(bytes));
            assert!(has_error(&effects, says), "{says}: {effects:?}");
            assert_eq!(subscription.scene().version(), None);
        }
    }

    #[test]
    fn a_snapshot_that_cant_be_fetched_is_tried_again_after_a_pause() {
        let mut subscription = following(5, &[1]);
        subscription.received(1, &snapshot_message(9));
        let effects = subscription.fetched(3, Err("404 Not Found".into()));
        let why = "The scene's snapshot couldn't be fetched: 404 Not Found";
        assert_eq!(effects[1], lost(why));
        let (pause, _) = wait(&effects);
        assert_eq!(subscription.due(pause)[0], connecting(Some(5)));
    }

    #[test]
    fn a_first_answer_of_changes_to_a_subscription_for_a_snapshot_is_refused() {
        let mut subscription = Subscription::default();
        subscription.connect(core(None));
        subscription.opened(1);
        let effects = subscription.received(1, &changes(&[added(1, 1)]));
        assert!(has_error(&effects, "for a snapshot with changes"));
        assert!(subscription.scene().is_empty());
    }

    #[test]
    fn the_events_of_what_was_given_up_are_ignored() {
        let mut subscription = following(5, &[1]);
        subscription.received(1, &snapshot_message(9));
        subscription.received(1, r#"{"type":"resync"}"#);

        assert_eq!(subscription.received(1, &changes(&[added(6, 2)])), []);
        assert_eq!(subscription.fetched(3, Ok(snapshot(9, &[]))), []);
        assert_eq!(subscription.closed(1, 1006, ""), []);
        assert_eq!(subscription.opened(1), []);
        assert_eq!(subscription.due(1), []);
        assert_eq!(subscription.scene().version(), Some(version(5)));
    }

    #[test]
    fn another_core_is_followed_from_a_snapshot() {
        let mut subscription = following(5, &[1]);
        let other = Core::new("http://127.0.0.1:6000", None).unwrap();
        let url = "ws://127.0.0.1:6000/subscription/socket".into();
        let opened = Effect::Open { socket: 3, url };
        let effects = subscription.connect(other);
        assert_eq!(
            effects,
            [Effect::Close { socket: 1 }, connecting(None), opened]
        );
    }

    #[test]
    fn a_stop_closes_the_socket_for_good() {
        let mut subscription = following(5, &[1]);
        assert_eq!(subscription.stop(), [Effect::Close { socket: 1 }]);
        assert_eq!(subscription.closed(1, 1006, ""), []);
        assert_eq!(subscription.stop(), []);

        // Even a pause that was due: there is no core to open a socket to.
        let mut subscription = following(5, &[1]);
        let (pause, _) = wait(&subscription.closed(1, 1006, ""));
        subscription.stop();
        assert_eq!(subscription.due(pause), []);
    }
}
