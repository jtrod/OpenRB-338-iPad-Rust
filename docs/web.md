# The web player's audio path

The web version (milestone m-6) plays songs live in the browser. This document describes how
the engine's audio reaches the browser (task-171), as the user decided in task-170 on
2026-11-27: path C, the engine in an AudioWorklet as its own wasm instance, the UI talking to
it with `postMessage`, no shared memory, the stable toolchain, no cross-origin isolation
headers. The native player (`orb-player` with cpal, `docs/building.md`) is unchanged.

The build (crates, scripts, the pinned wasm-bindgen-cli) is in `docs/building.md`, "The web
player".

## 1. Two instances

| Where | Module | What runs |
|---|---|---|
| The page's main thread | the page's module (wasm-bindgen): `crates/orb-web`, the UI (task-172, section 7), or the test page `crates/orb-web-demo` | `orb_player::remote::Player` and `orb_player::web::WebOutput` |
| The AudioWorklet (the browser's audio thread) | `crates/orb-worklet`: a plain wasm module with a C ABI, no imports | `orb_player::worklet::Host`, which owns a native `orb_player::Player` and its `Audio` |

The two share no memory: every message is an `ArrayBuffer` in the format of `orb_player::wire`
(a tag byte, then little-endian fields), transferred through the `AudioWorkletNode`'s
`MessagePort`.

The worklet's module is fetched by the page (`WebOutput::start(url)`) and passed to the node in
`processorOptions.wasm` as bytes; the processor script (`crates/orb-player/src/web/processor.js`,
embedded in orb-player and loaded from a Blob URL) compiles it with `WebAssembly.Module`
(falling back to the asynchronous `WebAssembly.instantiate`) and an empty import object. It
needs no wasm-bindgen glue in the worklet, where `TextDecoder` and other APIs are missing.

## 2. The UI half: `remote::Player`

It has the methods of the native `Player` that the UI's `Port` uses, with the same signatures:
`send`, `snapshot`, `tracks`, `collect_garbage`, `build`, `build_new`, `load`, `set_mod`,
`startup_sound`, `process`. It is `Send`: the transport (`remote::Transport`) of the web output
holds only an id, and the `MessagePort` lives in a thread-local of `orb_player::web` (wasm32
without atomics has one thread). The differences from the native player:

- **Load.** A `Command::Load(Box<Engine>)` cannot cross instances. `remote::Player::build` builds
  the engine on the UI side as natively (so the load's refusal, the tracks and the patterns are
  the UI's to read) and keeps its recipe, keyed by the process-unique build id the engine
  carries (`Engine::build_id`): the song's load image
  (`wire::LoadImage`: the form, the msg 36 globals, the msg 41 data blocks of the form, the
  tracks and the msg 37 batches, everything `Engine::load` reads, `orb_engine::song::LoadSource`)
  or "a new empty song", and the kit. Sending the engine sends the recipe plus the engine's four
  pattern arrays; the worklet builds the song with `Engine::load` and writes each pattern that
  differs with `Engine::pattern`. So an engine may be changed after it is built only in its
  patterns, which is what the UI does (the new song's template, `crates/orb-ui/src/template.rs`).
  Sending an engine the player did not build (or built more than `remote::RECIPES` builds
  before) panics, as the native player's process-globals assertion does.
- **Kits.** A `SampleSet` goes once as its 46 samples' audio (`wire::ToWorklet::Kit`), then by
  id; the player remembers the last `remote::KITS` it sent. `Command::Preview` of a kit's sample
  goes as kit and slot, any other sample as its audio. `InitSong` and `InitLoop` take a fresh
  `Pool` made in the worklet.
- **The queue** never refuses; `send` fails only for a data block or a pattern of the wrong
  length, as natively. `collect_garbage` returns 0: the worklet drops what its player lets go of.
- **The snapshot** is the last one the worklet sent; `snapshot()` and `tracks()` first take the
  messages that arrived. Before the worklet's first one, the snapshot is the one the native
  player starts with. `unapplied()` counts the messages the latest snapshot does not show yet
  (each snapshot carries the count of messages the worklet had taken before the engine call it
  shows). This is what the UI's "a snapshot newer than the commands" rule (`Link::sync`,
  `Port::follow_frames`) needs on the web, where the delay is not one engine call.

## 3. The worklet half: `worklet::Host`

Messages and `process()` run on the worklet's one thread, so the commands of the messages taken
before a render quantum are in the player's queue when it starts, and they apply at the start of
the next 1024-frame engine call, as natively. `process()` asks for 128-frame quanta; every eighth
one runs an engine call.

- **Samples.** At 44.1 kHz the engine's int16 samples go out as `x / 32768` in f32
  (`Audio::render_f32`), split into the node's two channels, unchanged.
- **Rate.** `WebOutput` makes the `AudioContext` with `sampleRate: 44100`. If a browser refuses
  that rate it makes one at the device rate, and the host resamples with the native output's
  resampler (rubato's sinc resampler, `crates/orb-player/src/resample.rs`, moved there from
  `output.rs` unchanged). Brave (which reports itself as Chrome 157) takes 44100.
- **Back to the UI.** After every engine call a snapshot (about 1 KB), and the tracks when their
  generation or revision changed. Once a second the processor script posts its own statistics
  (`{stats: {quanta, maxGapMs, dead}}`, not a wire message; `WebOutput::worklet_stats`).
- **Failures.** A malformed message makes the host send a wire `Error`
  (`remote::Player::take_errors`) and output silence from then on. A panic of the module is a
  trap (wasm32 aborts, nothing unwinds): the module's panic hook first keeps the message in a cell
  of its own (`orb_panic_len`, `orb_panic_ptr`, apart from the host's state, which the panicking
  call still holds), and the processor script reads it, sends it as a wire `Error` with the
  JavaScript error, and calls the module no more; the node outputs silence.
- **A song load** runs on the audio thread (the engine is built from its image in the
  worklet's message handler). The UI side's build of a shipped song took 1.0 ms in Chrome; the
  worklet's is the same work.

## 4. Starting and resuming

Browsers keep an `AudioContext` suspended until a user gesture. `WebOutput` listens to
`pointerdown`, `keydown` and `touchend` on the document, in the capture phase, and calls
`resume()` while the context is not running (in the capture phase because a page's own handlers
may stop the events: eframe stops its canvas's pointer and key events, so a bubbling listener never
heard a click on the panel, and Play stayed silent where the browser had not let the context
run already, task-172's review). Until task-329 it did the same on `visibilitychange` when the tab
was visible again. Now the return resumes a suspended context without a gesture where the browser
allows it, and a gesture rebuilds what does not come back (section 4.1).

**The startup sound waits for the first gesture** (the user's report of 2026-11-27: in Firefox and
Safari the mod's startup sound played only after a mouse click). The sound is the engine's,
queued when the mod opens, so the suspended context plays it at the first resume: before the
first click or key press there can be no sound, in any browser, and the page adds no overlay.
`GESTURES` (`crates/orb-player/src/web/mod.rs`) now lists `pointerdown`, `pointerup`, `mousedown`,
`mouseup`, `click`, `keydown`, `keyup` and `touchend` (it had `pointerdown`, `keydown`, `touchend`),
all in the capture phase, so whichever event a browser counts as its user activation resumes the
context (Firefox counts `keydown` except Escape and `mousedown`/`pointerdown` of a mouse, Safari
`click`, `touchend` and `keydown`; a modifier key alone is no activation in either, and Escape none
in Firefox). `keydown` was listened to before, so a key press is expected to have started the audio
already; which of the events each browser accepted could not be checked by an agent (Firefox and
Safari are the user's).

### 4.1 After an interruption: resume, stop or rebuild (task-329)

**The user's first report (iPhone, 2026-11-28).** When the app lost focus (another app, the lock
screen, a call) the song stopped, and Play made no sound again until a reload. What the code did:

- It made one AudioContext and one worklet node for the page's life (`OUTPUT` in
  `crates/orb-ui/src/web.rs`).
- Its one recovery was `resume()` on that context at the next gesture. The promise was dropped,
  so a refused resume and a resume that left the worklet silent went unseen.
- Nothing checked that the worklet still rendered. The UI kept the last snapshot, still playing,
  and Play went into a dead port.
- The resume guard `state() != Running` was not the cause. web-sys 0.3.106's `AudioContextState`
  has no "interrupted", but wasm-bindgen turns an unknown string into a hidden invalid variant,
  which is not `Running`.
- Which iOS failure the iPhone shows is [G]: a resume refused while the context is
  "interrupted", or a context "running" whose worklet renders nothing. `?debug-audio` shows it on
  the phone.

**The user's second report (the same day).** The page was opened and played in Reddit's in-app
browser. After that the audio went on in the background, and every in-app browser of any app
played it, with no way to stop it. The supervisor's reading, [G]: iOS's in-app browsers
(SFSafariViewController) run in one shared process, SafariViewService. Closing the view did not
stop the page or its AudioContext, and every later in-app browser reuses that process.

**The user's decisions of 2026-11-28.** A first answer, "a hidden page means a stopped song",
was replaced the same day: "we don't want it to stop anywhere, only if it's needed for
recovery". Then, between the options below, "do A":

- **On iOS and iPadOS WebKit** (every browser there and the in-app browsers) a hidden page stops
  the song: `visibilitychange` to hidden, `freeze` and `pagehide` close the context, and the song
  shows stopped at once. Back on the page it stays stopped; the next tap plays from where it
  stopped. The detection, `recovery::ios_webkit`, is pure and tested: an iPhone, iPad or iPod
  user agent, or iPadOS's Mac user agent with `navigator.maxTouchPoints` above 1. `?ios` in the
  page's URL forces it (the checks on a desktop browser). The console says which applies
  (`OpenRB-338: a hidden page stops the song` or `plays the song`).
- **Everywhere else** a hidden or blurred page plays on. Only an unload (`pagehide` that is not
  persisted) closes the context. Back on the page a context the browser suspended is resumed
  without a gesture; if that does not bring the sound back within 1.5 s, the song shows stopped
  and the next tap rebuilds. The UI always matches what is heard.

Why iOS stops on hidden, not only on `pagehide`, [G]: in the second report the sound went on in
SafariViewService after the view closed, so the page was not unloaded. WebKit stops a document's
AudioContext when the document is torn down, and a `pagehide` that is not persisted is that
teardown. A persisted `pagehide` comes only with a navigation into the back/forward cache, and
closing the view is not a navigation. At most the page sees `visibilitychange` to hidden (WKWebView
hides the page when its view leaves the window). So a stop on `pagehide` alone would leave the
in-app browser's leak. On iOS, Safari suspends a hidden page's Web Audio anyway, so stopping there
loses nothing (round 1 found the song silent on return before the recovery; round 2 confirmed the
panel then shows it stopped).

The alternatives considered and not taken:

- **B**: never stop on hidden, and set `navigator.audioSession.type = "playback"`, so that iOS
  lists Web Audio in Control Center with a working stop (section 4.3). The side effects: the song
  plays with the phone on silent, it interrupts other apps' audio, and a leaked in-app page would
  keep playing until it is stopped from Control Center.
- **C**: never stop on hidden and accept the leak.

**The recovery.** `crates/orb-player/src/recovery.rs` is a state machine without the browser,
tested natively. `orb_player::web::WebOutput` feeds it these inputs, each with its time:

- the context's state, read from `AudioContext.state` as a string (`statechange` and every
  check);
- each message of the worklet (a snapshot every engine call, 23 ms);
- `visibilitychange`, `freeze` (on the document), `pagehide`, `pageshow`, `focus` and `blur` (on
  the window);
- the gestures (section 4's `GESTURES`);
- a check every 500 ms.

The rules:

| What | Then |
|---|---|
| The page is hidden (`visibilitychange` to hidden, `freeze`, a persisted `pagehide`) | on iOS and iPadOS WebKit: leave (the context is closed at once, the wake lock let go, the song shows stopped; the output is broken). Elsewhere: nothing, the song plays on |
| The page is unloaded (`pagehide` that is not persisted) | leave, everywhere |
| The page is shown again (`visible`, `pageshow`, `focus`), and its context ran and no longer runs | `resume()` without a gesture; if the song does not sound again within 1.5 s it is broken |
| The context is closed | broken |
| A context that ran stops running while the page is visible (iOS's "interrupted": a call, Siri) and is not back within 1.5 s | broken |
| The context runs, the page is visible, and the worklet posts nothing for 1.5 s | broken (the audio thread stopped) |
| The worklet posts only its statistics or an Error (a trapped or failed worklet) | not counted as alive: broken after 1.5 s, as a silent one |
| A gesture's `resume()` does not bring the context to running within 1.5 s | broken |
| A gesture, and the output is broken, or its context ran once and no longer runs | rebuild |
| A gesture, and the context never ran (the autoplay rule before the first gesture) | `resume()` |
| The page is hidden | nothing else is judged |

**When nothing is heard, the UI says so at once.** On every new break (`Shared::judge` in
`orb_player::web`) the output closes the context, so a context that comes back late cannot sound
under a panel that shows the song stopped. It lets the wake lock go, tells the owner
(`WebOutput::take_stopped`) and asks for a repaint. The owner's frame calls
`remote::Player::stop_offline`:

- Stop is posted for the next worklet.
- The snapshot shows the song stopped at once, with silent meters and nothing unapplied, as one
  engine call after a Stop would.
- What the old worklet still posts is dropped, because a snapshot already on its way showed the
  song playing again (seen in Brave).

The wake lock and the Media Session follow what is heard (`WebOutput::audible`).

**The iPhone round 1 (the user, 2026-11-28, https LAN server).** "wake hold works. audio recovers
after losing focus. though the UI is not updating until a tap (shows as playing). nothings shows up
in control center". The cause of the stale panel, [C] from the code: the Stop sent at the first
frame after the return went to the closed worklet. The UI's snapshot kept the old worklet's last
one (playing) and counted the Stop as unapplied. `Link::follow` takes the engine's values only
when nothing is unapplied, so the panel's play light stayed lit until a tap's rebuild brought a
new snapshot. A missing repaint was not the cause: the page's own notify already asked for one
on the return. Fixed by `stop_offline`. Checked in Brave via the extension: after `hide` and
`show`, with no input, the state showed `playing: false, unapplied: 0` and the Play button was
dim; the next Play rebuilt and played from the bar's start. The design has changed since
(the user's decisions above). The same fix now serves every break.

**The rebuild.** The new AudioContext is made and resumed inside the gesture's handler, because
iOS starts a context only there. Any later event of the same gesture resumes it again, since
Safari counts `touchend` or `click`, not `pointerdown`. The worklet's module, kept from the start,
is added to the new context, and the node is made asynchronously. `WebOutput::poll_recovery` then
swaps the new context and node in and closes the old ones. Only a `WebOutput` that called
`enable_rebuild` rebuilds; the test page (`crates/orb-web-demo`) does not, and a gesture there
only resumes.

The wake lock takes a held sentinel as the lock held, so a lock that the browser ends without a
`release` event would be asked for again only after a hide or a Stop. No browser is known to do
that.

**The song again.** On the swap, `App::web_audio_frame` (`crates/orb-ui/src/web.rs`) does this:

1. `remote::Player::reconnect` posts `Init` to the new worklet with the open song's kit and forgets
   the kits sent before.
   - It keeps the snapshots' frames and generations counting up from the old worklet's, so the
     link's `tracks_from` and frame marks still hold.
   - It returns the commands that put the song back:
     - normally `Locate(tick)` of the latest snapshot, then `Play` if that snapshot played, then
       the Play, Stop and Locate messages the snapshot does not show applied (the Stop of a left
       page and the Play that rebuilt count);
     - after a Load that was never applied, only the messages after that Load.
2. The song as Save writes it (`App::song_for_save`: the panel's edits, the patterns, the recorded
   tracks, the mod's name) is converted and built (`Link::rebuild_song`) before the reconnect,
   and queued with `Link::reload`. That is `Link::load` without making the panel new: the panel
   already shows this song. A song that does not convert or load is not reconnected: the output
   is marked broken (`WebOutput::restore_failed`), the song shows stopped, and the next tap
   rebuilds and tries again.
3. The commands go after it.
4. The document is not touched: its file, its modified flag and its kit stay. The status line says
   "Audio restarted (why)".

After a stop the song plays again from the start of the bar where it stopped (the engine's Stop
locates there). The worklet's engine starts with fresh device state: the tails of the delay and the sounding notes
are lost, and so is an Undo of an Initialize command, which the old engine held.

**Testing aids.** These stay in the build, since the user's iPhone check needs them:

- `?ios` in the page's URL makes a hidden page stop the song, as on iOS.
- `?debug-audio` in the page's URL puts a line in the status line every frame: the context's
  state, the wake lock's state, and the latest recovery event.
- `state()` (orb-web) reports `context` (the recovery's view, "interrupted" included),
  `rebuilding`, `events` (the last 12), `wake`, `media` and `audible`.
- `debug_audio(what)` (orb-web; `WebOutput::debug`) stands in for what Brave cannot do:
  - `suspend`: the context is suspended;
  - `interrupt`: the same, reported as "interrupted";
  - `close`: the context is closed;
  - `stall`: the processor stops rendering and posting (a `{debug: "stall"}` message to
    `processor.js`);
  - `hide`, `show`: the page counts as hidden, as `visibilitychange` to hidden would, then shown;
  - `hide-suspend`: as `hide`, with the context suspended, as a browser may do;
  - `hide-dead`: as `hide-suspend`, but the context stays "interrupted" whatever `resume()` does
    (iOS refusing a resume without a gesture);
  - `media-play`, `media-stop`: what the Media Session's handlers do.
- Every recovery event also goes to the console as `orb audio: ...`.

### 4.2 The screen wake lock (task-329)

On an iPhone a locked screen suspends the page's audio. So while the song is heard
(`Snapshot::playing` and `WebOutput::audible`, each frame) `orb_player::web::wake` holds
`navigator.wakeLock.request("screen")`, and lets it go on Stop. The browser lets the lock go when
the page is hidden: the sentinel's `release` event clears it. The lock is asked for again on
`visibilitychange` to visible while the song is wanted. On iOS, where a hidden page stops the
song, the next Play asks for it. A grant that arrives after Stop is let go at once. There is
no settings switch.

The API needs a secure context: https, which GitHub Pages is, or localhost. Over http on a LAN
address `navigator.wakeLock` is missing, and so is `AudioContext.audioWorklet`, which is also
secure-context-only, so the page cannot play there at all. Safari has the API from iOS 16.4
(Home Screen web apps from 18.4). On the iPhone the lock holds in Safari and Brave, but not in an
in-app browser (opened from the Gmail app or Telegram): there the screen still locks (the user's
check, task-330, 2026-11-28; whether the API is missing there or refused is not known [G]). The
song itself plays and recovers there as in Safari. Without the API, or when a request is refused, nothing changes
but one console line (`orb: no Screen Wake Lock API here ...` or `... was refused: ...`).

### 4.3 The Media Session (task-329)

`orb_player::web::media` tells the system what plays, so that a sound the page makes shows in
Control Center and on the lock screen with a working stop:

- `navigator.mediaSession.metadata` is a `MediaMetadata`: the title is the song's name (the
  document's, "Untitled" for a new song) and the artist "OpenRB-338". `playbackState` is
  "playing" while the song is heard, else "paused". Both are set only when they change.
- The handlers: "play" is a gesture for the output (it may rebuild), then the UI sends Play;
  "pause" and "stop" close the context at once, as an unload does, and the song shows stopped.
  A browser that does not know an action refuses only that one.
- Without the API nothing changes but one console line (`orb: no Media Session API here`).

**iOS: Control Center shows nothing (the iPhone round 1).** WebKit picks the Now Playing session
from the page's media sessions by `isNowPlayingEligible()` (`MediaSessionManagerCocoa::
nowPlayingEligibleSession`, Source/WebCore/platform/audio/cocoa/MediaSessionManagerCocoa.mm).
The client's default is `false` (`PlatformMediaSessionInterface.h`). `AudioContext` overrides it
(Source/WebCore/Modules/webaudio/AudioContext.cpp, WebKit main, read 2026-11-28): a Web Audio
context is eligible only when its destination is connected, it was not suspended by script, and
`navigator.audioSession.type` is "playback" or "play-and-record" (`hasPlayBackAudioSession`, under
`ENABLE(DOM_AUDIO_SESSION)`). orb sets no audio session type, so its context is never eligible and
the Media Session's metadata has nothing to attach to. This is [C] for WebKit main; [G] for the
shipped iOS Safari the user has, whose WebKit may differ. The Media Session code stays: desktop
browsers and Android show it.

Two ways to appear there, neither taken here:
- **`navigator.audioSession.type = "playback"`** (the Audio Session API, Safari 16.4 and later;
  one feature-detected line). Per the source above this makes the AudioContext eligible. Its side
  effects: iOS's playback category ignores the Ring/Silent switch (the song plays with the phone
  on silent, where Web Audio is muted today), interrupts other apps' audio instead of mixing, and
  lets audio go on in the background. The user chose not to (option B of section 4.1).
- **An `<audio>` element**: the worklet node into a `MediaStreamAudioDestinationNode`, its
  `stream` as the `srcObject` of an `<audio>` element that plays, the node no longer connected to
  `ctx.destination`. It is not done. The risks: added output latency (the media element's own
  buffering, tens of milliseconds or more, so the panel lags the sound); a second resampling or
  mixing stage outside the engine's 44.1 kHz path, which the bit-exact output loses; a
  MediaStream on iOS may switch the audio session to the play-and-record category (the speaker
  route and volume change); the element has its own autoplay rule and play() promise; and a
  playing media element is what iOS keeps alive in the background, the very leak of the second
  report.

### 4.4 Checked (Brave via the extension, which reports itself as Chrome 157; macOS, 2026-11-28)

`http://localhost:8347/OpenRB-338/web/?debug-audio`, the new song (the template), playing. Each
case was set off with `debug_audio`, then Play was clicked on the panel.

The first design (a return to the page resumed without a gesture), before the second report:

| Case | Seen | After Play |
|---|---|---|
| `stall` | "broken: the audio worklet stopped" 1.9 s later | rebuilt in 0.1 s, plays on from tick 2902; generation 1 to 2 |
| `close` (tempo raised 140 to 142 before) | "context closed" | rebuilt, plays on, the tempo shows 142, the title keeps its `*` |
| `suspend`, `interrupt` | "context suspended", "context interrupted" | rebuilt, plays on from 11475, 12245 |
| Stop, `stall`, Play | stopped at 16128 (the bar start) | rebuilt, plays from 16128 |

The second design (a hidden page stopped the song everywhere), with the same cases, before
the user's decisions: each hidden page closed the context and released the lock, and each Play
rebuilt and played on. Its numbers are in the task's notes.

The final design (`http://localhost:8347/OpenRB-338/web/?debug-audio`, with `&ios` for iOS mode):

| Case | Seen | After Play |
|---|---|---|
| Desktop, `hide` while playing | plays on: the tick went from 748 to 1872 while hidden; the wake lock released while hidden and held again at `show` | |
| Desktop, `hide-suspend`, then `show` | the context suspended while hidden; resumed without a gesture at `show`, the song went on (2559 to 3224) | |
| Desktop, `hide-dead`, then `show` | the resume did not take: 2 s after `show`, with no input, "broken: the audio context did not resume" and the song stopped at its bar's start (6144) | rebuilt, plays from 6144 |
| Desktop, `pagehide` with `persisted: true` (a dispatched event) | plays on | |
| Desktop, `pagehide` with `persisted: false` | "pagehide: unload", the context closed, the song stopped | |
| Desktop, `stall`, `close`, `interrupt` | each broken; the context closed and the song shown stopped at once (playing false, unapplied 0) | each rebuilt and played |
| iOS mode (`?ios`), `hide` while playing | the context closed, "the page was left", the song stopped (playing false, unapplied 0); the Play button dim after `show` with no input | rebuilt, plays from 768 |
| `media-stop`, `media-play` (the second design) | closed and paused; rebuilt and playing, `metadata` "Untitled" / "OpenRB-338" | |

- Without the APIs (a copy of the page that hides `navigator.mediaSession` and
  `navigator.wakeLock` before the app starts; the second design): Play played, the rebuild
  played on, and the console had one line for each missing API.
- A real tab switch could not be made: a tab the extension opens does not hide the page.
- Not checked by the agent: an iPhone (task-329's first and last criteria are the user's), a
  song with a mod (the kit goes through `Link::kit`, as the loopback test's does), and the
  system's own media controls (the handlers were called through `media-play` and `media-stop`).

## 5. Measured (Brave via the extension, which reports itself as Chrome 157; macOS, 2026-11-27)

With the test page (`scripts/web-demo.sh --serve`, `http://localhost:8338/`):

- Before a gesture the context is suspended; the first click plays. The context runs at
  44100 Hz.
- `AudioContext.playbackStats` over 55 s of playing, including the busy-thread tests: 0 underrun
  events. Average output latency 30.6 ms (`outputLatency` 32 ms, `baseLatency` 5.8 ms).
- A busy main thread (a 3 s spin; 40 ms spins every 50 ms for 5 s) does not interrupt the
  audio. The UI gets no snapshots while it is blocked (they arrive after) and cannot send.
- A command (tempo) shows in a snapshot 3.2 to 25.3 ms after it is sent (mean 13.4 ms over 20):
  the wait for the next engine call (up to 23.2 ms) plus the two messages. It is heard about
  the output latency later.

Not measured by the agent: Firefox, listening, and a real hide and show of the tab (the
automation could not hide the tab; the resume path was checked by suspending the context and
dispatching `visibilitychange`).

## 6. For the UI's web build (task-172)

- `Port` requires `Send`; `remote::Player` is `Send`. `Port::build` takes `&self`, as
  `remote::Player::build` does.
- The settings in localStorage and the WAV/FLAC export on the main thread (task-170) need
  nothing of this path: the export renders with its own engine (`orb_engine::frame::export`).
- `follow_frames` is not enough on the web (the message delay varies); use `unapplied()`.
- **No MIDI input on the web page** (task-373): Options > MIDI Input... and Help > Standard MIDI
  Mapping... are the native standalone app's only (`docs/midi.md` section 6). Web MIDI is not trivial here: the browser
  asks the user for the permission (`navigator.requestMIDIAccess`, asynchronous, and Firefox
  needs a site permission add-on), it is not in Safari, and the port list changes by events
  rather than by listing; midir's `webmidi` back end would also add `js-sys`/`web-sys`
  features to the pinned web set. `orb_player::midi_in` builds on wasm32 (the choice type the
  settings use) without midir, which is a native dependency only.

## 7. The page (task-172)

`crates/orb-web` is the page's module; `index.html` (in that crate) loads it and calls its
`start(canvas, worklet_url)`, which is `orb_ui::web::start` (`crates/orb-ui/src/web.rs`). The
build is `scripts/build-web.sh` (`docs/building.md`, "The web page"); what the user sees differ
from the desktop app is in `docs/ui_spec.md` section 26.

- **Start.** eframe's `WebRunner` (its panic handler first), then orb-ui's panic hook, the
  settings from `localStorage`, `WebOutput::start` with the worklet's module URL (relative to
  the page), a `remote::Player` over its transport with the built-in kit, and a `Link` over it
  (`Link::with_port`, the port `WebPort`). Then the standalone app's `App` with the menu, as
  `main.rs` makes it, on a new empty song.
- **The port.** `WebPort` passes `remote::Player`'s methods through. `Port::follow_frames` is 0
  and `Port::unapplied` is the player's: the link takes the engine's values into the panel only
  from a snapshot that shows every command sent (`unapplied() == 0`), and the panel repaints
  while one does not (`Link::moving`). Natively `unapplied` is 0 and nothing changes.
  `Port::take_errors` gives the worklet's errors, which `App::check_audio` shows once.
- **Files.** `orb_cli::fs` is the file system of the library and the UI: `std::fs` natively, a
  memory file system on wasm32. The page puts there what the pickers give (`/Songs/<name>` for a
  song or a single mod, `/Mods/<folder>/...` for a picked mods folder, only its `.rbm` files)
  and what is dropped onto the canvas (eframe reads dropped files; a `.rbs` opens, a `.rbm` joins
  the Mods folder, `/Mods/Dropped` when none was picked). The pickers are `<input type=file>`
  elements kept in the page (`orb-pick-song`, `orb-pick-mod`, `orb-pick-mods-folder` with
  `webkitdirectory`), so a check can give them files: set the input's `files` from a
  `DataTransfer` and dispatch `change`.
- **Save and Export ask the browser** (the user's decision of 2026-11-27; no in-app save
  dialog on the web). `web::pick_save` calls `window.showSaveFilePicker` with the suggested
  name and the type (`.rbs`, or `.flac` as `audio/flac`) where the browser has it; the chosen
  `FileSystemFileHandle` comes back as `Picked::SaveTo` (an `AbortError`, the picker closed,
  as `Picked::SaveCancelled`: nothing is saved, a pending "save, then go on" is dropped; any
  other error falls back to the download). Without the picker the target is a download named
  after the song. `App::web_save_to` makes `/Songs/<name>` the song's path and keeps the target
  with the document's number (`App::web_target`, `App::doc_serial`: a new number whenever a
  song replaces the document, by Open, New, a drop, the start or a plugin's song load, and not
  on a save), so Save writes there again only for that document at that path; a song opened
  later, even of the same name, goes through Save As (the state is `document::SaveSlot`, tested
  natively; task-327). A download target has no file to write again, so each Save downloads
  again (a browser set to ask where to save shows its own dialog each time), and the song's
  name is the suggested one. In Brave, the user's observation (2026-11-27) is that Save keeps
  asking where to save while Chrome writes in place; the likely cause (not confirmed) is that
  the picker appears but the page cannot write to the chosen file, so the save falls back to
  a download each time. When the picker fails the status line shows "(downloaded: the
  browser's save picker failed)" (seen with a rejecting stub, not with Brave's own failure)
  (task-327);
  `web::write_target` writes the bytes (`createWritable`, `write`, `close`) or downloads them
  (a Blob URL on a clicked link), and `Picked::Written` ends the save (the status line, then a
  pending New or Open goes on; a failure marks the song modified again and shows the error).
  Like the file pickers, `showSaveFilePicker` needs the user activation of the click or key
  press that ran the command.
- **Export** (task-170) runs on the page's thread after the target is chosen: `menu::WebExport`
  steps `orb_engine::frame::export::Export` (the export driver's calls, the same order on the
  same buffer as `export::export`, which is now built on it) for 12 ms per frame, then encodes
  FLAC by `orb_cli::encode::FlacSteps` (flacenc's single-threaded encoder, frame by frame; the
  same file as `encode`), 12 ms per frame. The web exports FLAC only (the user's decision of
  2026-11-27, narrowing task-170's WAV and FLAC). The status line shows the step and its
  percent.
- **Settings** are the TOML text of the native file under the `localStorage` key
  `/OpenRB-338/OpenRB-338.toml` (`settings.rs`: `read_text`, `write_atomic`).
- **A panic** goes to eframe's handler (`console.error` with the message and the stack), then to
  orb-ui's hook, which logs a line with the version and shows the page's error box
  (`#orb-error`) with the message and a Reload button. The module is dead after it (wasm32
  aborts). `?debug-panic` in the page's URL panics in the first frame (the box's check).
- **For checks.** `window.orbState()` (from the module's `state()`) returns what the last frame
  saw: the context's state and rate, the renderer (section 7.7), the engine's frames, tick,
  play state and generation, the commands not shown yet, the song's kit, the status line, the
  number of errors, the worklet's statistics (`quanta`, `maxGapMs`, `dead`), Chrome's
  `playbackStats` (underruns) and whether the loading screen is gone.
  `window.orbSuspendAudio()` suspends the context, as a browser does before the first gesture,
  so a check can see the next click or key press resume it.
- **Loading.** `index.html` covers the page with an opaque loading screen (`#orb-loading`) that
  takes every click: it shows the download of the page's module with a bar (a streamed `fetch`
  of `orb_web_bg.wasm`, given to wasm-bindgen's `init`), then "Starting", then the app's steps
  ("Starting the audio", "Drawing the panel" with the share of the panel's parts rasterized).
  On the web the parts are rasterized 30 ms per frame (`app::flush_slice`; natively on all
  cores at once, unchanged). `App::web_frame` hides the screen and gives the canvas the
  keyboard once a complete frame has no part left to rasterize: no half-drawn panel and no menu
  before then.
- **Redrawing.** After the start, a part whose new size waits for its slice is drawn from the
  last size rasterized (`PartTextures::ready`), so a resize shows the old pixels scaled for a
  moment, never a gap. A part with no rasterized texture of any size (a skin never drawn: View >
  Modern after a start in Classic; or one whose textures were dropped after 120 unused frames)
  is "fresh": when a slice leaves fresh parts waiting, `web::redraw_progress` shows the loading
  screen again with "Drawing the panel... N%" until none waits. Fresh parts done within one
  slice show nothing, as the frame that asked for them is drawn whole. The classic skin's
  bitmaps are not rasterized and need no screen.
- **Text.** eframe adds a glyph rasterizer on the web that draws a glyph the fonts lack on a
  2D canvas and reads it back with `getImageData` (`eframe::web::canvas_glyphs`), which Chrome
  warns about ("Multiple readback operations using getImageData are faster with the
  willReadFrequently attribute set to true"). The page removes it
  (`egui::Context::set_glyph_rasterizers(Vec::new())`): the text uses the app's fonts only, as
  natively, and nothing on the page reads pixels back.
- **Open** (the user's decision of 2026-11-27, task-172's review). File > **Open...**
  and Ctrl/Cmd+O open the browser's file picker directly (`web::pick`, no in-app browser on the
  web for local files), as do Mods > Choose File... and Mods > Choose Mods Folder... (the folder
  picker). Ctrl/Cmd+N, O and S run their menu items' commands (`Cmd::New`, `Cmd::Open`,
  `Cmd::Save`), so a shortcut does what its item does; before the review Ctrl/Cmd+O opened the
  in-app browser while the menu item opened the picker. Chromium and Firefox count the keydown
  as the user activation a picker needs; the picker opens in the frame after it, within the
  activation's time (checked: `navigator.userActivation.isActive` was true at the input's
  click). The collections are File > Open from Collection... and Mods > Use Collection (section 9).
- **The mods folder is read lazily.** A picked mods folder can be large (the user's is 326 mods,
  1 GB). For each `.rbm` at its top the page runs `rbm::Walk`, the walk `Rbm::parse` itself
  runs, over `File.slice`s of the file: the CAT header, every chunk header (an overrun fails),
  the start of every `EMBF` up to its name's NUL, every 1280-byte INFO body, and the trailing
  bytes check, but not the samples. So a mod gets the same result as natively: a file the
  parse refuses has no name and matches no song (`tests/walk.rs` in `rbm` compares the walk,
  fed only what it asks for, with the former parse on damaged mods). Each read takes at least
  1024 bytes, so a chunk header and the `EMBF` name after it are one read, and 128 mods are
  walked at once (`PARALLEL_CHECKS`), with "Reading the mods folder NAME ... K of N" in the
  status line. The page keeps the browser's `File` handle and enters the file in `orb_cli::fs`
  as lazy (`insert_lazy`: listed, its size, its INFO for `mods::scan` and `session::mod_info`;
  `read` fails until the bytes are there). A mod's bytes are read when it is used: a song
  opened whose mod it is (`App::web_open_song`), a Mods menu choice of it (`App::command` defers
  `UseKit` and `ChooseVariant`), each through `App::web_load_then` ("Reading NAME ..." in the
  status line), and then kept.

### 7.1 Checked (Brave via the extension, which reports itself as Chrome 157; macOS, 2026-11-27)

Served from a local static server under `/OpenRB-338/web/`, with the shipped songs and the four
recrypted shipped mods as fixtures from the same server, given through drops and the pickers'
inputs:

- The panel shows and scales to the window (two window sizes); before a gesture the context
  is suspended, then it runs at 44100 Hz.
- Calm (built-in kit), dropped: Play plays (frames and tick advance, the bar display counts).
  Fonda Workout opened through the song picker after the four mods were given to the folder
  picker: its kit is `/Mods/Picked/MSM2.rbm` (found by its INFO name), the panel shows the MSM
  splash, Play plays.
- Save of Fonda Workout after Options > Vintage: the downloaded file (20342 bytes, SHA-256
  `75438b1b...`) is the native app's save of the same edit byte for byte (the headless app,
  `App::save_to`); dropped back and saved again, it equals the native re-save (`abbc1256...`).
- Export of Calm (5 min 18 s): WAV and FLAC download, equal to `orb render`'s files
  (`54560491...`, 56013828 bytes; `01991887...`, 19594661 bytes). FLAC export took 7.2 s; the
  longest frame during it was 70 ms (before the encoding was stepped: one 5.8 s frame).
- Settings (theme, Mods folder) were there after a reload. `?debug-panic`: the error box, the
  console has the message, the stack and the version line.

### 7.2 The user's review (Brave, 2026-11-27) and its fixes, checked in Brave via the extension (it reports itself as Chrome 157)

- **Play did nothing** (no sound, the steps stood): the context stayed suspended. `WebOutput`
  listened for the gestures on the document in the bubbling phase, and eframe stops the canvas's
  pointer and key events, so no click on the panel and no key reached it; the agent's first
  checks passed only because Chrome had let that origin's context run already. Reproduced
  (context `Suspended` after a click on Play), fixed by listening in the capture phase (section
  4). After the fix, with the context suspended first (`orbSuspendAudio()`): a click on Play,
  and Space, each resumed it and played (the startup song, a dropped song, a song through the
  song picker with its mod from the folder picker); the worklet's quanta advanced, its longest
  gap 6 ms, `playbackStats` 0 underruns, also with the main thread busy 40 ms of every 50 ms.
- **Loading**: the loading screen and the sliced rasterizing of section 7 (before, `index.html`
  removed its text when `start` returned, and the half-drawn panel and the menu showed).
- **Open**: File > Open... and Ctrl/Cmd+O both open the browser's picker (Ctrl/Cmd+O
  opened the in-app browser before).
- **A 1 GB mods folder** (326 mods, `~/rb-mods/mods`, given to the folder picker's input): the
  INFOs were read in 214 ms, the wasm memory stayed at 27 MB; the Mods menu listed them; a song
  whose mod is Orbit 2.0 read that mod (5 MB) on opening and played (wasm memory 44 MB, with the
  classic skin's bitmaps of the mod); a Mods menu choice of another mod read it then (48 MB).
- **Separators**: the Options menu's separator before Program Synth... is back on the web, and
  every menu's separators are the native menu's.

### 7.3 The user's second review (Brave, 2026-11-27), checked in Brave via the extension (it reports itself as Chrome 157)

- **A half-drawn panel after View > Modern** in a page started in Classic: the modern parts
  were rasterized 30 ms a frame with no cover. Now the loading screen shows "Drawing the
  panel... N%" (1% to 98% over 3.2 s, 14 updates), then the panel is whole. View > Classic
  needs no screen (bitmaps). Resizes draw the last size meanwhile ("Redrawing" in section 7).
- **Save and Export without an in-app dialog**: checked with `showSaveFilePicker` replaced by a
  stub that returns a handle recording what is written (the real picker is a browser dialog a
  check cannot answer): Save As of a new song asked for `Untitled.rbs` with the `.rbs` type,
  wrote 16840 bytes and closed the file, and the title became the chosen name; Cmd+S then wrote
  the same handle again without asking; Export asked for `Test.flac` (`audio/flac`) and wrote
  94814 bytes starting with `fLaC`. A stub that rejects with `AbortError` saved nothing and the
  song stayed modified. With no `showSaveFilePicker` (as Firefox and Safari) Save As and
  Export downloaded `Test.rbs` and `Test.flac`.
- **The user's check of 95ab9f1, round 3** (Brave on macOS, 2026-11-27): Brave has
  `showSaveFilePicker`; the real save picker opened for Save As and the saved file kept its
  extension (the macOS panel showed the name without it). The skin switch's drawing progress,
  Save and Export, and the clean console were accepted: "all looks good".
- **The getImageData warning** came from eframe's glyph fallback ("Text" in section 7). After
  its removal the console was empty through a load, a switch to Modern and back to Classic,
  the menus, Save and Export.

### 7.4 The code review of task-172 (2026-11-27)

- **A kept save target outlived its document**: after Save As to a file, a song of the same
  name opened later saved into that file's handle without asking. The target is now kept with
  the document's number (section 7, "Save and Export ask the browser"; the plugin's song load
  takes a new number too); `tests/menu.rs` in orb-ui checks that the number changes on Open
  (also of the same name or the same file) and New, and not on Save As or Save.
- **The lazy INFO skipped the parse's checks** (a tail shortcut and a header walk without the
  overrun, `EMBF` name and trailing checks): now `rbm::Walk`, shared with `Rbm::parse`.
  `tests/walk.rs` checks it on 18 synthetic mods built in the test (11 of them damaged), not
  on real mod files. On the user's 326 mods (1 GB), from `~/rb-mods/mods`, read only, in
  Brave (reports itself as Chrome 157): 30356 reads of
  31 MB in all, 3.5 s (81 s one by one; 4.5 s 32 at a time; 3.5 s 128 at a time), the wasm
  memory unchanged (31 MB); the song `orion.rbs` then read and played its mod `Orbit2.rbm`.
  Before, with the shortcut, the scan took 0.2 s.

### 7.5 wasm SIMD and wasm-opt (task-323, Brave via the extension, which reports itself as Chrome 157; macOS, 2026-11-27)

The page's module is built with `-C target-feature=+simd128` and optimized by binaryen
`wasm-opt -O3 -g --enable-simd` (version_133, `scripts/binaryen.sh`; flags in `docs/building.md`
"The web page"). The worklet's module is built without the flag and is byte for byte the same.
Measured in one Chrome tab at one window size on localhost, the page started in Classic
(`theme = "classic"` in localStorage), then View > Modern; the time is the loading screen of
"Drawing the panel" from its first update to its hiding (a MutationObserver on `#orb-loading`):

| | before | after |
|---|---|---|
| Modern first drawing, runs | 3334, 3363, 3357 ms | 2167, 2129, 2111 ms (a first run after the new page's first load: 5278 ms, not repeated) |
| median | 3357 ms | 2129 ms (median of all four: 2148 ms) |
| start with Modern (navigation to the screen hidden) | 3355, 3417 ms | 2394, 2473, 2748 ms |
| `orb_web_bg.wasm` raw | 19,121,175 bytes | 16,883,373 bytes |
| gzip -9 | 9,222,400 bytes | 8,967,038 bytes |
| name section / named functions | 2.47 MB / 16105 | 1.33 MB / 9178 |
| `orb_worklet.wasm` | 320,382 | 320,382 (identical) |

The name section is kept by `-g`: 16,105 named functions unoptimized, 9,178 with wasm-opt.
The two changes were not measured apart. The classic start (no drawing) was not timed.

### 7.6 The visitor count (task-325)

`index.html` carries the GoatCounter script (`data-goatcounter` =
`https://openrb338-web.goatcounter.com/count`, `async src="https://gc.zgo.at/count.js"`): page
views only, cookieless, in the web app's own dashboard https://openrb338-web.goatcounter.com
(the landing page counts to https://openrb338.goatcounter.com, docs/building.md). It is the
page's only third-party request besides raw.githubusercontent.com (the collections). It loads
async in the `<head>`, so it does not hold up the loading screen; if it fails (offline,
blocked, localhost) nothing else changes.

### 7.7 The renderer: WebGPU, else WebGL2 (task-360)

eframe 0.37 draws the page with wgpu 30 (`eframe::WebOptions::default()`, renderer `Wgpu`).
egui-wgpu 0.37's default setup asks for `PRIMARY | GL`, which on the web is WebGPU and WebGL2
(wgpu's `webgl` feature is on: egui-wgpu's default features), and creates the instance with
`wgpu::util::new_instance_with_webgpu_detection` (`WgpuSetup::new_instance`, egui-wgpu
`src/setup.rs`): when `navigator.gpu` is missing, or `navigator.gpu.requestAdapter()` gives
no adapter (wgpu `src/util/init.rs`, `is_browser_webgpu_supported`), WebGPU is dropped and
the page draws with WebGL2. So a browser with `navigator.gpu` but no adapter falls back by
itself; the page needs no check of its own.

- **`?webgl`** in the page's URL asks wgpu for its GL backend only (WebGL2), on a browser
  that has WebGPU (`web_renderer::webgl_param`). The WebGL2 fallback below chooses it by
  itself when WebGPU fails at the start, and `?webgpu` undoes that choice.
- **The renderer in use** is logged at the start (`OpenRB-338: renderer: wgpu BACKEND TYPE
  NAME`) and is `renderer` in `window.orbState()`: `BrowserWebGpu Other ` (Brave gives
  WebGPU no adapter name) or `Gl Other Brave`. How it was chosen is logged as `OpenRB-338:
  renderer choice: auto|webgl|fallback (REASON)` and is `rendererChoice` (`auto`: WebGPU,
  else WebGL2; `webgl`: `?webgl`; `fallback`: the fallback's) and `fallbackReason` (the
  failure that made the fallback choose WebGL2; null when not `fallback`, or when the reason
  is not known because the browser did not keep the choice) in `window.orbState()` (task-374).
- **No renderer at all** (neither WebGPU nor WebGL2: hardware acceleration off, WebGL
  disabled) fails eframe's start; when eframe's error is wgpu's "Failed to create surface for
  any enabled backend" (no context for the canvas) or "No suitable graphics adapter found"
  (no adapter), the page's error box says "this browser cannot draw the panel: it gives the
  page neither WebGPU nor WebGL2 (is hardware acceleration off?)" with eframe's error under
  it; any other start error shows as "the page could not start its renderer: ERROR"
  (`web_renderer::start_error`). Never a blank page. The WebGL2 fallback below does not act
  on these: it follows a start error only when wgpu chose a WebGPU adapter. A browser with
  `navigator.gpu` but no WebGPU adapter starts on WebGL2 (egui-wgpu drops WebGPU), so when
  that start fails too, or no adapter is found at all, the page shows this box, with no
  reload (task-374).
- **The texture limit (task-362).** egui-wgpu 0.37 asks every device for
  `max_texture_dimension_2d` 8192 (`WgpuSetupCreateNew::without_display_handle`, src/setup.rs,
  over `downlevel_webgl2_defaults()` for GL and `Limits::default()` for WebGPU), whatever the
  adapter has. On a GPU whose WebGL2 allows 4096 `request_device` then fails and the page
  showed its start error box: "OpenRB-338 could not start: Limit 'max_texture_dimension_2d'
  value 8192 is better than allowed 4096" (a real Android phone, the user, 2026-12-02; the
  wording is wgpu-core's, so WebGL2). The page now wraps egui-wgpu's device descriptor and asks
  for `min(8192, the adapter's limit)` (`web_renderer::texture_limit`), for WebGPU and WebGL2.
  Everything follows the device's limit:
  - egui's `max_texture_side`, which eframe takes from the device: the font atlas and
    `app::part_texture`'s cap of the panel's part images (`capped_hint`, task-153; a part too
    big is rasterized smaller and drawn scaled);
  - the canvas, whose drawing buffer is the surface texture (eframe sizes it to the CSS size
    times the DPR, with no cap; wgpu refuses a larger surface, and its GL backend then panics):
    `web::clamp_canvas` sets the canvas's CSS `max-width` and `max-height` to
    `floor((limit - 1) / DPR)` CSS px when the device is made and in every frame, and makes
    the drawing buffer smaller at once when it is over the limit (the first frame, a DPR
    change). On a window larger than the limit the panel is drawn in a canvas that does not
    fill it, on the page's background.
  - `?max-texture=N` (N >= 64) lowers the limit further, for the checks. With WebGPU it
    changes nothing: Brave's WebGPU device reported 8192 with `?max-texture=2048` [C] (Brave
    via the extension, 2026-12-02), and WebGPU devices in general probably get at least the
    default 8192 whatever is asked [G]. Use it with `?webgl`.
  - The classic skin's panel image is 624N x 510N for a bitmap set of scale N, and the splash
    pictures are small; none comes near 4096.
- **wgpu errors no error scope caught** (task-362): the browser's WebGPU only logs them to
  the console (nothing in eframe or egui-wgpu sets `onuncapturederror`), and wgpu's own GL
  backend panics on them (wgpu 30 `src/backend/wgpu_core.rs`, `default_error_handler`). The
  page sets the device's handler (`Device::on_uncaptured_error`, `web::uncaptured_error`):
  the first error shows in the error box ("The panel's renderer reported an error, so the
  panel may not be drawn. ..." with wgpu's text), the first 10 are logged, and the page goes
  on (one box, however many errors come). `?debug-gpu-error` makes a texture one pixel over
  the limit on purpose, the handler's test (as `?debug-panic` is the panic hook's).
- **`window.orbState()`** has `textures`: `limit` (the device's `max_texture_dimension_2d`),
  `largest` (the largest texture so far, of egui's textures and the canvas, by the longer
  side) and `canvas` (the drawing buffer), and `gpuErrors` (the uncaptured errors so far).
  The largest egui texture is the font atlas, as wide as the limit (8192x32, 4096x32 ...).
- **A lost WebGL context** (the browser's GPU process crashed or was reset) is not recovered
  by wgpu's GL backend or eframe: the canvas would stay empty. `index.html` listens for
  `webglcontextlost` on the canvas and shows the error box ("The browser lost the page's
  graphics (its GPU process stopped or was reset), so the panel cannot be drawn. Reload the
  page to start again."), removing the loading screen if it is still up.
- **A lost WebGPU device** (task-363; the `GPUDevice.lost` promise resolves: a GPU process
  crash, a driver reset, the browser reclaiming the device) is not recovered either: egui-wgpu
  0.37 and eframe 0.37 set no lost callback and make no new device, and the canvas keeps its
  last frame or stays dark. The page sets wgpu's lost callback on the device eframe made
  (`Device::set_device_lost_callback` on `CreationContext.wgpu_render_state`'s device, only
  when the backend is `BrowserWebGpu`; WebGL2 keeps index.html's `webglcontextlost` handler);
  on WebGPU wgpu 30.0.1 implements it as a `then` on `GPUDevice.lost` (`src/backend/webgpu.rs`
  `set_device_lost_callback`, the reason mapped to `Destroyed` or `Unknown`). The callback
  (`web::device_lost`) logs `OpenRB-338: the WebGPU device was lost (REASON): MESSAGE`, removes
  the loading screen and shows the error box once, with the context-lost box's words and the
  browser's message under them (`web_renderer::device_lost`); an uncaptured wgpu error after
  it does not replace the box. `window.orbState()` has `deviceLost`.
  - The page never destroys its device: wgpu's WebGPU device does nothing when dropped
    (`impl Drop for WebDevice`, a no-op) and eframe's `WebPainterWgpu::destroy` only drops the
    render state. So a `Destroyed` reason shows the box only under `?debug-device-lost`, and
    between `pagehide` and `pageshow` (the page being left or reloaded) no loss shows a box.
  - **`?debug-device-lost`** calls `device.destroy()` 3 s after the device is made, the
    callback's test (as `?debug-gpu-error` is the error handler's); inert unless given.
  - Not checked: a real GPU process crash (`brave://gpucrash` would restart the GPU process of
    the user's whole browser), so the `Unknown` reason and its message are not seen yet.
- **The WebGL2 fallback (task-374).** egui-wgpu falls back to WebGL2 only when WebGPU has no
  adapter (above); a WebGPU that has an adapter but fails afterwards was not retried. A web-app
  user (2026-12-04, device not known) got the error box "Vulkan Error (format not supported)
  RGBA8Unorm". Now a WebGPU failure in the start window makes the page switch to WebGL2 by
  itself (`web::renderer_failure`, `web::use_webgl`):
  - **What counts** (only while the renderer is WebGPU, `BrowserWebGpu`): eframe's start error
    when the choice is `auto` and wgpu chose a WebGPU adapter (its device or its surface
    failed; the device descriptor callback notes the adapter's backend, `WEBGPU`, and
    `web_renderer::start_falls_back` decides); a wgpu error no error scope caught; a lost device; the surface's `Lost`
    status three times (eframe's `on_surface_status`, wrapped by `web::surface_status`: wgpu
    30 reports `Lost` when the canvas's `configure` threw or `getCurrentTexture` failed,
    `src/backend/webgpu.rs`; one may be passing, eframe makes a new surface after each).
  - **The start window**: from the start until 10 s after the panel is first drawn whole (the
    loading screen gone; `web_renderer::START_WINDOW_MS`, `in_start_window`). A failure after
    it shows its error box as before, now with a **Try compatibility mode (WebGL)** button
    (`#orb-error-webgl` in index.html, shown by `web::show_renderer_box` on WebGPU only) that
    does the same switch.
  - **The switch**: the error box says "WebGPU failed while the page started, so the page
    switches to compatibility mode (WebGL) and reloads ..." with the reason (no buttons), the
    choice is kept in `localStorage` under `/OpenRB-338/renderer` (`webgl`, a new line, the
    reason; `web::storage_set`, so a blocked storage only logs "not remembered: ..."), and the
    page loads its address again with `webgl=fallback` added to the query
    (`web_renderer::fallback_url`, `location.replace`, which drops `webgl`, `webgpu` and
    `debug-webgpu-fail`). The console has `OpenRB-338: switching to WebGL2 (remembered for
    this browser | not remembered: ...): REASON`.
  - **No reload loop**: the new page draws with wgpu's GL backend only, from its query
    whatever the storage kept, and a WebGL2-only page never falls back (`Choice::webgl_only`);
    so if WebGL2 fails too, the existing error boxes show. Later visits read the remembered
    choice and start with WebGL2 (`rendererChoice: fallback`). The app's own address changes
    (song links) drop `webgl=fallback`; with a blocked storage a later visit tries WebGPU
    again and, failing, falls back again: one reload per visit, never a loop.
  - **The way back**: `?webgpu` clears the remembered choice (WebGPU, else WebGL2, and the
    fallback armed again); `?webgl` forces WebGL2 as before (`rendererChoice: webgl`).
  - **Not under the boxes' own tests**: `?debug-gpu-error` and `?debug-device-lost` turn the
    automatic fallback off for their page, so they still show their boxes (with the button on
    WebGPU).
  - **`?debug-webgpu-fail[=error|lost|start]`** simulates the failure, on WebGPU only (inert
    on WebGL2, so the reloaded page works): `error` (or bare) makes the over-limit texture of
    `?debug-gpu-error`, `lost` destroys the device 1 s after it is made, `start` asks the
    device for one more than the adapter's `max_texture_dimension_2d`, so `requestDevice`
    fails and eframe's start fails. The fallback's reload drops the switch.
  - **What is known about "RGBA8Unorm"** (no device to try yet):
    - [C] the canvas surface is `Rgba8Unorm` or `Bgra8Unorm`: wgpu 30.0.1's WebGPU surface
      lists `Rgba8Unorm`, `Bgra8Unorm` (and `Rgba16Float` where the browser configures it)
      with `navigator.gpu.getPreferredCanvasFormat()` first (`WebSurface::get_capabilities`),
      and egui-wgpu 0.37's `preferred_framebuffer_format` takes the first of `Rgba8Unorm` or
      `Bgra8Unorm`; eframe 0.37 configures the canvas with it and `view_formats` of the same
      format (`web_painter_wgpu.rs`). [G] On Android the preferred format is `rgba8unorm`
      (from a web search: Brandon Jones, Google, Vulkanised 2024, "WebGPU on Android":
      Android canvases go through an `AHardwareBuffer`, which has RGBA8 and no BGRA8; not
      checked on a device).
    - [C] egui-wgpu's textures (the font atlas, the panel's parts) are `Rgba8Unorm` with
      `TEXTURE_BINDING | COPY_DST` (`renderer.rs`); the page makes no texture of its own
      (`?debug-*` aside) and uses no storage textures.
    - [G] the spelling `RGBA8Unorm` is Dawn's (Chrome's WebGPU) name of the format, not
      wgpu's (`Rgba8Unorm`), and "Vulkan Error" names Dawn's Vulkan backend: Chrome on
      Android, whose driver refused an RGBA8 image (`VK_ERROR_FORMAT_NOT_SUPPORTED`), most
      likely the canvas's (on Android the canvas goes through an `AHardwareBuffer`, which has
      RGBA8 but no BGRA8, so `Bgra8Unorm` would not help) or egui's `Rgba8Unorm` texture.
    - [G] asking another format is not a fix: the WebGPU spec guarantees only `rgba8unorm`
      and `bgra8unorm` canvases (and `rgba16float`, which egui-wgpu does not pick), and on
      Android `bgra8unorm` has no `AHardwareBuffer` format (the same web search; not tried).
      The fallback is the fix.
  - **Checked in Brave via the extension** (it reports itself as Chrome 157; macOS,
    2026-12-04; `window.orbState()` read after each load):
    - `?webgpu`: `BrowserWebGpu`, `rendererChoice` `auto`, the key absent, no box.
    - `?debug-webgpu-fail`: the page loaded again (a `navigate`, once) as `?webgl=fallback`,
      `Gl Other Brave`, `fallback`, `fallbackReason` Dawn's "Texture size ([Extent3D
      width:8193, ...]) exceeded maximum texture size ...", the key kept, no box; the plain
      address then started with WebGL2 and `fallback` from the key alone.
    - `?webgpu&debug-webgpu-fail=lost`: fallback with "The WebGPU device was lost
      (Destroyed): Device was destroyed."; `=start`: fallback with "The renderer did not
      start: ... Failed to execute 'requestDevice' on 'GPUAdapter': Required limit (16385) is
      greater than the supported limit ...".
    - With the choice remembered, `?debug-gpu-error` (WebGL2 failing too): its box, without
      the button, no reload. `?webgpu&debug-gpu-error` and `?webgpu&debug-device-lost`: their
      boxes with the button; the button loaded the page with WebGL2 (`fallbackReason` "The
      error box's button, after: ...").
    - A copy of the page whose `localStorage` getter throws `SecurityError` (blocked storage),
      with `?debug-webgpu-fail`: it started, fell back once to `?webgl=fallback`, drew the
      panel with WebGL2 (`fallbackReason` then empty; null since review round 1), no loop.
    - `?webgl`: `Gl Other Brave`, `rendererChoice` `webgl`; `?webgpu` then cleared the key.
    - Not seen: a real WebGPU failure (no such device here) and a `Lost` surface.

**The Android Emulator report (2026-12-02).** The user's first Android test (Android Emulator,
Medium Phone API 37, arm64, Chrome 145) showed a dark empty page after the loading screen, and
Chrome's console "No available adapters.". The task guessed that the page had no WebGL2
fallback; that is refuted (checked over DevTools, `adb forward tcp:9222
localabstract:chrome_devtools_remote`):
- `navigator.gpu` exists, `requestAdapter()` gives `null` ("No available adapters." is
  Chrome's warning for it), and the page's canvas holds a `webgl2` context: wgpu's adapter is
  `Gl Cpu Android Emulator OpenGL ES Translator (ANGLE (Google, Vulkan 1.3.0 (SwiftShader
  Device ...)))`. In 35 s the page drew 39 frames (39 `blitFramebuffer` to the canvas, 17,524
  `drawElementsInstanced`) with no WebGL error, the loading screen went away, and a tap then
  Space played the song (`orbState`: context running, frames advancing, no errors).
- Yet nothing of it shows: with the page's background set to red the whole page is red, so
  the canvas is never composited. A WebGL2 canvas of a test script, cleared to green, does not
  show either, while a 2D canvas beside it does. The emulator's Chrome composites no WebGL
  canvas: the emulator's log says "API level 37 requires GLES 3.1, forcing software rendering
  for GLES" (`gles_mode_selected:swangle`), although chrome://gpu reports WebGL and WebGPU as
  hardware accelerated.
- So with the emulator's default GPU mode (SwiftShader, forced on API 37) the blank page is
  the emulator's, not the page's; the page cannot detect a canvas the browser does not composite
  (its own WebGL calls and read-backs all succeed).
- **With `-gpu host`** (`emulator -avd Medium_Phone_API_37.0 -gpu host -no-snapshot-save`,
  `gles_mode_selected:host`) Chrome draws WebGL and the page. WebGPU still has no adapter, and
  wgpu picks WebGL2: `Gl IntegratedGpu Android Emulator OpenGL ES Translator (Apple M1 Pro)`.
  The user ran webglsamples.org/aquarium there; over DevTools `webgl` gave "WebGL 1.0 (OpenGL
  ES 2.0 Chromium)" and `webgl2` "WebGL 2.0 (OpenGL ES 3.0 Chromium)" on that renderer, neither
  lost, and the page (main, 2026-12-02) drew the whole panel (checked by the supervisor).
- **Right after a cold start into host mode** Chrome's GPU process can abort on every WebGL
  context (logcat: `[FATAL:ui/gl/gl_version_info.cc:73] Chrome runs only on top of OpenGL ES
  through either ANGLE or native: VERSION = `, thread CrGpuMain); after three such crashes the
  system killed Chrome's browser process (signal 9). Then a test page's WebGL2 context is lost
  at once and nothing WebGL shows; the page shows the context-lost error box, or, once Chrome
  gives no WebGL2 context, the start error box. In the supervisor's boot this stopped after
  Chrome restarted. In two later boots (task-360's checks, 19:04 to 19:20) it went on through
  every restart of Chrome (`am force-stop com.android.chrome`, five in all), two aborts per
  start, with current main's page too (its start error box once).
- **Chrome 145 in the API 37 emulator composited no WebGL canvas in the failing boots, the
  aquarium included (task-362, 2026-12-02).** Task-360 saw
  the page load on WebGL2, its context not lost, and stay dark; the supervisor saw it again
  on main (intermittently: another boot drew the panel). Checked in a boot where it happened
  (Chrome 145, over DevTools; the check scripts are in task-362's notes):
  - the page works: its frame loop runs (60 `blitFramebuffer` to the canvas and 27,199 draw
    calls in 3 s), the canvas is sized (CSS 411x810, drawing buffer 1080x2127, DPR 2.625),
    the loading screen is `display: none` and nothing covers the canvas, and `readPixels` of
    the canvas after a frame gives the panel's colors;
  - but in that boot Chrome composited no WebGL canvas at all (observed in that boot, not
    known beyond it): webglsamples.org/aquarium alone in a freshly
    started Chrome (fps 56, no GPU-process abort) shows its page and overlay but no fish, and
    a five-line page with a WebGL2 canvas cleared green each frame shows only its 2D canvas.
    Chrome's own capture (DevTools `Page.captureScreenshot`) misses the WebGL canvas too, so
    it is not the emulator's display;
  - Vivaldi in the same boot drew WebGL: the aquarium, and the whole panel. The renderer
    strings, as read: Vivaldi's `orbState().renderer` (wgpu's adapter name) was `Gl
    IntegratedGpu ANGLE (Google (Apple), Android Emulator OpenGL ES Translator (Apple M1 Pro),
    OpenGL ES 3.0)`; Chrome's was `Gl IntegratedGpu Android Emulator OpenGL ES Translator
    (Apple M1 Pro)`, and its `WEBGL_debug_renderer_info` `UNMASKED_RENDERER_WEBGL` read over
    DevTools was `Android Emulator OpenGL ES Translator (Apple M1 Pro)`. That Chrome runs on
    the emulator's GLES without ANGLE is read from these strings only [G].
  - A separate Chrome defect there: `navigator.gpu.requestAdapter()` aborts Chrome's GPU
    process (the `gl_version_info.cc:73` abort above) and resolves to `null`; a page that only
    calls it reproduces it, a page without it does not. wgpu's WebGPU detection calls it at the
    page's start (egui-wgpu 0.37.0 `src/setup.rs:131` calls
    `wgpu::util::new_instance_with_webgpu_detection`, which calls
    `is_browser_webgpu_supported` at wgpu 30.0.1 `src/util/init.rs:122`, whose
    `gpu.request_adapter()` is at `:90`), so logcat shows one abort per page load; Chrome
    restarts its GPU process and the page draws on WebGL2. It is not what makes the page dark
    (the aquarium is dark without it).
  The page cannot see this: every WebGL call and read-back succeeds. So the Android checks use
  the emulator with `-gpu host` and a browser in which a WebGL sample page draws (Vivaldi, or
  Chrome when the aquarium draws).
- **The user's phone (Vivaldi, 2026-12-02)** showed the start error box of the texture limit
  above, which this page fixes. Whether the dark page reported first was the same failure is
  not known.

Checked in Brave via the extension (it reports itself as Chrome 157; macOS, 2026-12-02): the
default page draws with `BrowserWebGpu`, as before; `?webgl` draws with `Gl Other Brave`, and
the two screenshots (1259x892) differ in 138 of 3,371,760 color bytes by more than 16 (JPEG
noise; mean difference 0.008). With `?webgl`, `WEBGL_lose_context.loseContext()` on the
page's canvas shows the context-lost error box.

Checked for task-362 (2026-12-02), each with `orbState().textures` and no wgpu error unless
asked for:
- Vivaldi in the emulator (`-gpu host`, 1080x2400, DPR 2.625): desktop mode (980x1708 CSS px,
  canvas 2572x4485, limit 8192) draws the panel; `?max-texture=4096` draws it with the canvas
  at 2572x4095 (CSS 980x1560); `?max-texture=2048` at 2045x2045 (CSS 779x779, the rest of the
  page its background). Landscape (980x281 CSS px, canvas 2572x738) draws, at 8192 and 4096.
- A high-resolution display (`adb shell wm size 2160x3840`, `wm density 560`: DPR 3.5, the
  only AVD being the phone): portrait (617x940 CSS px, canvas 2160x3290) and landscape (canvas
  3840x1610) draw at 4096.
- Brave via the extension (Chrome 157, macOS, 1259x892 CSS px at DPR 2, the largest window
  the screen takes): the default page (`BrowserWebGpu`) and `?webgl` draw with the canvas at
  2518x1784; `?webgl&max-texture=2048` draws with the canvas at 2046x1784, largest texture
  2048x32.
- `?debug-gpu-error` shows the box once with wgpu's text: in Brave on WebGPU (the browser's
  "Texture size ... exceeded maximum texture size ...") and in Vivaldi on WebGL2
  ("Validation Error ... Dimension X value 8193 exceeds the limit of 8192"); `gpuErrors` 1.
- The native app's screenshots (`--screenshot`, and `--demo --screenshot`, at the default
  size) are byte-identical to main's: the change is in the web page's code only.

Checked for task-363 in Brave via the extension (it reports itself as Chrome 157; macOS,
2026-12-03), all [C]:
- `?debug-device-lost` on WebGPU (`BrowserWebGpu Other `): 3 s after the start the console has
  the destroy warning and `the WebGPU device was lost (Destroyed): Device was destroyed.`, and
  the error box shows once, over the panel's last frame, with "Device was destroyed." under the
  text and its Reload button (which reloads the page); `deviceLost` true, `gpuErrors` 0, one
  box, no loading screen. No uncaptured wgpu error followed in the next seconds: the lost
  device's calls give none.
- The same page with a synthetic `pagehide` dispatched before the destroy: the loss is logged
  but no box shows (`deviceLost` false).
- A reload of the default page, and leaving it for another URL: no lost line in the console
  (the extension keeps the console across navigations), so Brave does not resolve `lost`
  while the page unloads, and no box.
- The default page draws as before (`BrowserWebGpu`, limit 8192, canvas 2518x1784, no error);
  `?webgl` (`Gl Other Brave`) with `WEBGL_lose_context.loseContext()` shows the context-lost
  box as before, without the browser's message, and `deviceLost` stays false.

## 8. The collection index: `orb web-index` (task-173)

The page cannot list a GitHub repository (60 unauthenticated API requests an hour) or read the
mods to find one by its INFO name (326 mods, about 1 GB). The deploy runs, once per release,

    orb web-index --songs rb-songs/songs --mods rb-mods/mods \
        --songs-commit SHA --mods-commit SHA -o index-v2.json --output-v1 index.json

and the page fetches `index-v2.json` (8.5), then only the song and the mod it needs, from `raw_base` +
`path` (raw.githubusercontent.com sends `Access-Control-Allow-Origin: *`; a path is the file's
name as git stores it, so the page percent-encodes it). The subcommand is a developer tool,
hidden from `orb --help` (task-137). The Pages workflow does not run it in one piece: it caches
one part per collection and combines them (8.4). Code: `crates/orb-cli/src/webindex.rs`; test:
`crates/orb-cli/tests/web_index.rs`.

**The output is deterministic**: compact JSON on one line, tables sorted by the bytes of the
path, no timestamp, one trailing newline; the same files and commits give the same bytes. A path
is relative to the repository root: it starts with the name of the folder given (`songs/...`,
`mods/...`), `.rbs` and `.rbm` in any letter case, `/` separated, UTF-8 (a name that is not fails
the run). Songs are found in the folder and all the folders below it; mods in the top level of
the folder only, as `orb_cli::mods::scan` and the web page read a mod folder (a mod in a
subfolder is not indexed and never matches). A file that cannot be read does not stop the run:
it is listed with `size` and `sha256` null and the read error.

### 8.1 Format, version 2

The page downloads the file, so it is compact: each table has its `columns` once and its rows as
arrays (no key names per entry), folders and mods are numbers, a hash is base64url. Top level:

| Key | Value |
|---|---|
| `format` | `"orb-web-index"` |
| `version` | `2` (task-338); a change of a key's meaning, or a removed key or column the page reads, raises it; a column added at the end does not, and neither does a removed column no page reads (`last_event_bar` and `loop_start_bar`, task-348). Version 2 added four columns before `mod_variants` (which `combine` appends to the part rows), so the cached parts of version 1 are not read |
| `songs_repo`, `mods_repo` | `{name, commit, raw_base}`: `name` is `"rb-songs"` / `"rb-mods"`, `commit` the `--songs-commit` / `--mods-commit` text or null, `raw_base` `https://raw.githubusercontent.com/pingw33n/<name>/<commit>/` (pinned to the commit, so a later push never mismatches the index) or null without the commit |
| `mods_dir` | the mods' folder in `rb-mods` (`"mods"`) |
| `song_dirs` | the songs' folders, sorted, each relative to the repository root (`"songs"`, `"songs/Some/Folder"`) |
| `song_columns`, `songs` | the columns of a song row, and the rows, sorted by folder path then file name |
| `mod_columns`, `mods` | the columns of a mod row, and the rows, sorted by file name |

A **song row** has the columns `dir`, `file`, `size`, `sha256`, `error`, `format`, `version`,
`title`, `mod_name`, `tempo_bpm`, `mode`, `loop_on`, `loop_bars`, `mod_variants`. The song's path is
`song_dirs[dir] + "/" + file`.
- `size` (bytes) and `sha256` (the file's SHA-256, base64url without padding, 43 characters; the
  alphabet is `A-Z a-z 0-9 - _`).
- `error`: null for a song orb reads; else why it cannot (the text `orb render` gives, or the
  read error), and every column after it is null.
- The facts are those of `orb info --json` (`SongFacts`, so the page and the CLI agree), only the
  ones the browser shows: `format` (`"rbs"` or `"rb1x"`), `version`, `title`, `mod_name`,
  `tempo_bpm`, and, for the random choice (task-338, section 9.5): `mode` (`"song"` or
  `"pattern"`), `loop_on` (1 or 0) and `loop_bars` (the loop's length in bars). `last_event_bar`
  and `loop_start_bar` were columns until task-348 and are gone: no page read them, and
  `orb info` now gives the song positions (`last_event`, `loop_start`; they are not in the index).
  Dropping two columns the page does not read needs no version bump: the page takes a column by
  name and one that is missing is null (`Table::cell`), so the pages of format 2 deployed before
  task-348 read the new file (8.5). The rest of `orb info` (text, web page, copyright, shuffle
  and so on) is read from the song when it is opened.
- `mod_variants`: the indexes in `mods` of every mod whose INFO name is `mod_name`, in orb's
  order; the first is the mod `orb render` loads. The built-in kit is `mod_name` equal to
  `"Standard ReBirth"` exactly (the song then has no variants); any other song with no variants
  names a mod that is not in the collection.

A **mod row** has the columns `file`, `size`, `sha256`, `name`, `recrypted`, `error`. The mod's
path is `mods_dir + "/" + file`.
- `size`, `sha256`: as for a song.
- `name`: its INFO menu name, null when the file does not parse or has no INFO, which is when
  `Rbm::parse` and `info()` give none, `orb_cli::mods::scan`'s rule and the web page's.
- `recrypted`: 1 when the embedded key bytes cover every sample slot (the test of orb-ui's
  `ModStatus`, docs/rbm.md 12.4), else 0 (an unrecrypted mod, a file that does not parse).
- `error`: null, or why the file does not parse or cannot be read.

### 8.2 The mod lookup rule

Unchanged from task-145, task-150 and task-151: a song's mod is found by its INFO name only,
compared ignoring ASCII case (`mods::names_match`), never by file name. The mods that match are
`mod_variants`, in the byte order of their file names (`mods::byte_order`, `AXIOM.rbm` before
`axiom(b3).rbm`), and the first is the default. A mod that is not recrypted takes part like any
other: it is found, and fails when its samples are loaded; the page marks it with `recrypted`.
`tests/web_index.rs` compares `mod_variants` with `mods::scan` and `mods::find_in_dir` over the
fixture's mod folder.

### 8.3 Measured (2026-11-27, macOS, release build)

On `~/rb-songs/songs` (commit `6e0b92e`) and `~/rb-mods/mods` (commit `bfbd8c9`): 5685 songs in
249 folders, 326 mods, 4.4 to 5.3 s (one thread; the cost is reading and hashing 1.2 GB and
parsing 326 mods and 5685 songs). 0 unreadable songs, 0 unrecrypted mods, every mod has a name;
2526 songs use the built-in kit, 3055 resolve to a mod file (33 of them to one of several
variants) and 104 name a mod that is not in rb-mods.

The size of the file, which the page downloads (GitHub Pages serves gzip):

| Format | Raw | gzip -9 | brotli |
|---|---|---|---|
| first version: objects per entry, hex hashes, every `orb info --json` fact, paths in full | 4,754,036 | 936,065 | 656,626 |
| this format (compact JSON, base64url) | 910,189 | 400,938 | 351,897 |
| this format with hex hashes | 1,042,739 | 440,065 | 353,460 |
| the same tables as tab-separated text | 782,256 | 392,874 | 348,292 |

Where the first version's bytes went (gzip, 5685 songs): the song text 278 KB, the hashes 217 KB,
the paths 61 KB, the title 42 KB, the web page 25 KB. The text and the other facts the browser
does not list are gone (the page gets them from the song it opens), and the hashes are the floor:
32 random bytes a file, 5685 + 326 files, about 190 KB however they are written. Tab-separated
text saves 2 % over the compact JSON and needs its own escaping and a hand parser (a title may
hold tabs or newlines, a list of mods has no cell), so the index stays JSON, which the page
already parses with serde.

### 8.4 Parts (task-322)

What the index derives from one collection alone is its **part**, so that the deploy clones a
collection only when its commit changed: `orb web-index --songs DIR --write-songs-part FILE`
writes the song rows (the first 11 columns, `dir` indexing the part's own `song_dirs`) and
`--mods DIR --write-mods-part FILE` the mod rows with `mods_dir`; each is compact JSON
`{format: "orb-web-index-songs-part" | "orb-web-index-mods-part", version, song_dirs |
mods_dir, rows}`. `--songs-part FILE` / `--mods-part FILE` take a part in place of the folder
(a folder and a part of the same collection together are refused). `mod_variants`, the one column
that needs both collections, is computed when the parts are combined, so it is current when one
part is old. The combined `index.json` is byte for byte the full run's (a full run is both
parts and the same combine); `tests/web_index.rs` checks it on the fixture, also with one part
older than the other, and on the real collections (rb-songs `a5985e2`, rb-mods `bfbd8c9`, 930,917
bytes). The part files carry the format version, so a part of another version is refused; the
cache key of the workflow holds a hash of the code that makes them (docs/building.md).

### 8.5 File names and format 1 (task-346)

The file is named by its format version: the page of format 2 fetches `index-v2.json`
(`collection::INDEX_URL`, with a unit test that ties it to `webindex::VERSION`), and a later
format bump changes the name (`index-v3.json`), so a web app still running or cached in a
browser (GitHub Pages serves old files from cache for a while, and an open tab keeps the old
app) never meets a format it refuses. The page asks for it with the request cache mode
`no-cache`, so a deploy's new index is seen.

`index.json`, the name the apps deployed before 2026-11-30 fetch, is **kept in format 1** (the
layout of before task-338: `"version": 1` and the song rows without `mode`, `loop_on`,
`loop_start_bar` and `loop_bars`, with `last_event_bar`; checked byte for byte against the old
orb's output on the same parts). `orb web-index ... --output-v1 FILE` writes it beside the main
output. Both files are made from the full rows of the parts, which still hold `last_event_bar` and
`loop_start_bar` (`webindex::ROW_COLUMNS`): `webindex::format_2` drops those two by name for
`index-v2.json` (task-348) and `webindex::format_1` drops the four columns of format 2 for
`index.json`, `scripts/build-web.sh --index-v1 FILE` publishes it as `index.json`, and the
Pages workflow passes both. It is a stale
copy for old apps only, to be removed by a later task (the first deploy after the user decides
it has been long enough; one release cycle is suggested): the new page never reads it.

## 9. The collections on the page (task-174)

The page offers the songs of rb-songs and the mods of rb-mods (the user's design of
2026-11-27: two entry points, File > Open... for the computer's files and File > Open
Collection... for the song collection; the mod collection is the Mods folder of a page load,
and Mods > Use Collection tells and switches it).
What the user sees is in `docs/ui_spec.md` section 26. Code: `crates/orb-ui/src/collection.rs`
(the index, the checks and the cache record; it builds on every target and its tests run
natively) and the section "the collections" of `crates/orb-ui/src/web.rs`.

- **The index.** At the start the page fetches `index-v2.json` next to it (a relative URL, with the
  request's cache mode `no-cache`, so a deploy's new index is seen; `scripts/build-web.sh --index
  FILE` puts it there, 8.5) and reads it with `collection::Index::parse` (format 2, the columns looked
  up by name). Every song and mod with a hash becomes a **lazy file** of the memory file system
  (`orb_cli::fs::insert_lazy`, section 7, "The mods folder is read lazily"): `/rb-songs/<path>`
  and `/rb-mods/<path>`, with the size, and for a mod an INFO holding its index name. So the
  in-app browser lists the folders of `/rb-songs/songs`, and `orb_cli::mods::scan` (the Mods
  menu, `find_preferring`, the remembered variant preference of task-151) works on
  `/rb-mods/mods` as on any mods folder, without a byte of a mod. The page does not read the
  index's `mod_variants`: the lookup is orb's own over the same names, which `mod_variants`
  equal (section 8.2, task-173's test). A failed index (none deployed, offline) is logged to the
  console; File > Open from Collection... then shows the error and asks for the index again.
- **The mods source.** At the start `settings.mods_dir` is `/rb-mods/mods` for the session,
  whatever `localStorage` holds; Mods > Choose Mods Folder... replaces it with a picked folder
  (section 7) for the session. Mods > Use Collection is checked while `mods_dir` is
  `/rb-mods/mods` (`collection::is_mods_folder`, `App::uses_collection`); `Cmd::UseCollection`
  then opens the folder picker (`web::pick(Pick::ModsFolder)`, so a cancel changes nothing),
  and when unchecked it sets `mods_dir` back (`App::web_use_collection`) and reads the Mods
  menu again. The picked folder's files stay in memory (the song may play one of them).
- **The in-app browser on the web** is reached only by File > Open from Collection... (Ctrl/Cmd+Shift+O,
  task-324; browser check in 9.3); its sidebar
  has the one place "Song collection" (`Browser::sidebar_body` on wasm32), no other places, no
  recent folders and no "Use as ... folder" buttons (the user's review of 2026-11-27).
- **Opening a song** (`App::web_open_song`: a song of the song collection, picked or dropped)
  asks about unsaved changes first, as natively, so a cancel downloads nothing; after Save or
  Don't Save, `App::web_fetch_and_open` downloads the song and its mod, then opens the song
  without asking again (`Picked::OpenNow`; the prompt's `Then::Open` goes there on the web).
- **A lazy file's source** is a picked `File` (a mods folder) or a collection file. When a song
  or the Mods menu needs a collection file (`App::web_load_then`: a song opened from the
  browser, its mod, a Mods menu choice), it is fetched (`fetch_into`), written
  into the memory file system, and then the waiting action runs (a song: download the song,
  then its mod, then open it).
- **The download.** `fetch_file` takes the file from the page's cache when it holds it and the
  bytes pass the check, else fetches its raw URL (`raw_base` + the path percent-encoded except
  the unreserved characters and `/`) with an `AbortController` (Cancel), reads the body as a
  stream for the dialog's progress, and checks the HTTP status (404: the collection changed since
  the index), a network failure (`navigator.onLine` tells "offline"), then the size and the
  SHA-256 against the index (`collection::File::check`). A file that fails is not used: the
  error stays in the download dialog, and nothing else changes (the song that plays plays on).
  A cancelled download or one replaced by the next is dropped when it ends.
- **The cache** (the Cache API, cache `orb-collection`; secure contexts only, so `localhost`, a
  `127.0.0.1` server or GitHub Pages; without it every use downloads). The key is a page-relative
  URL `orb-cache/sha256/<the index's base64url hash>`, so a file is found by its content whatever
  its path. **The cap** (the user's addition of 2026-11-27): `collection::CACHE_CAP`, 256 MB
  (256 x 2^20 bytes). The Cache API keeps no sizes or use times, so the page keeps a record in
  `localStorage` (`/OpenRB-338/cache-lru.json`: per key the size and the tick of the last use;
  `collection::CacheLru`). A hit and a store are uses (`CacheLru::admit`): before a store the least
  recently used files are deleted until the new file fits under the cap, and a file larger than
  the cap is not stored. A failed store (the browser's quota) is like any cache failure: the key
  leaves the record, the file opens from memory, no error is shown. The page requests no
  persistent storage (the user's choice), so the browser may evict the whole cache; the record
  then names files that are gone, which cost only their share of the cap until they are evicted
  from the record.
- **For checks.** `orbState()` adds `collection` (`"loading"`, `{songs, mods}` or `{error}`),
  `download` (name, done, total, error, or null), `cacheHits`, `downloaded` and `cancelled`.

### 9.1 Checked (Chrome, macOS, 2026-11-27)

Built with `scripts/build-web.sh --index` (rb-songs `6e0b92e`, rb-mods `bfbd8c9`, 910,189
bytes), served under `/OpenRB-338/web/` on a local port, the cache and its record cleared
first:

- The index: 5685 songs, 326 mods. Open from Collection... lists `/rb-songs/songs`; typing "orion"
  selects `orion.rbs`; Enter shows "Downloading orion.rbs", then the mod; the kit is
  `/rb-mods/mods/Orbit2.rbm` (5,064,616 bytes) and Play plays (0 underruns). The record:
  `orion.rbs` 28,092 bytes at tick 1, `Orbit2.rbm` at tick 2.
- After a reload, the same song: 2 cache hits, 0 downloads, and no request to
  raw.githubusercontent.com in the network panel.
- A mod chosen from the collection (then by Mods > Mod Collection..., replaced in the review
  below; the Mods menu downloads the same way): AXIOM.rbm, one request,
  `https://raw.githubusercontent.com/pingw33n/rb-mods/bfbd8c9.../mods/AXIOM.rbm`, 200.
- With the raw URLs answered by a stub while `orion.rbs` played: a 404, a rejected fetch with
  the browser offline, a short file, a file of the right size with another hash, and a slow
  stream cancelled each left the song playing; the first four showed their message in the
  dialog, the cancel "The download of orbitlife.rbs was cancelled" in the status line.
- A mods folder picked after the start (one `Orbit2.rbm`) takes precedence: `orion.rbs` then
  plays `/Mods/Picked/Orbit2.rbm`.

### 9.2 The user's review of dbf6037 (2026-11-27), checked in Chrome

- Mods > Mod Collection... is gone; **Use Collection** is a check item before Choose Mods
  Folder... Checked on a page load. Clicked checked: the folder picker's input was clicked (the
  check recorded it) and, with no choice, the item stayed checked. A folder given to the input
  (`CaveyRageRemix.rbm`): unchecked, the Mods menu lists that one mod. Clicked again: checked,
  "Mods from the collection: 317 mods" (326 files, 317 INFO names) and the collection's list.
- File > **Open...**; Ctrl/Cmd+O clicks the song picker's input.
- File > Open from Collection...: the sidebar shows "Song collection" only.
- The user's last changes (2026-11-27, not reviewed in a browser by the user, who approved the
  round-1 build): Use Collection moved before Choose File..., so the web's order is Use
  Collection, Choose File..., Choose Mods Folder...; "Choose file..." is "Choose File..." (Title
  Case) natively too.

### 9.3 Ctrl/Cmd+Shift+O (task-324)

File > Open from Collection... has the shortcut Cmd+Shift+O (Ctrl+Shift+O elsewhere). egui's
logical shortcut matching ignores an extra Shift, so Cmd+O (`shortcuts::OPEN`) used to match
Cmd+Shift+O as well (the user saw the file picker in Firefox); `shortcuts::consume` now refuses
a shortcut without Shift while Shift is held, and the app checks `OPEN_COLLECTION` first.

Checked in Chrome 2026-11-27 (macOS, a local build of the page without an index, so Open
Collection... shows its "index.json: HTTP 404" error box, which proves the command ran):
Cmd+Shift+O raised that box and clicked no file input; Cmd+O clicked the song input (`.rbs`)
and no box. The keys were sent by the extension's key action, so the check covers what the page
receives, not the browser's own menu bindings (Chrome has Cmd+Shift+O as Bookmark Manager; the
page's `preventDefault` is what must stop it, which a synthetic key cannot show). Firefox and
Safari: not checked by an agent. The user then checked the page served from the branch and a
macOS .app built from it and approved (2026-11-27: "324 is good"); the per-browser detail was
not reported, so no Firefox or Safari result is recorded here.

### 9.3.1 Ctrl/Cmd+Shift+I (task-336)

Mods > Info... has the shortcut Cmd+Shift+I (Ctrl+Shift+I elsewhere; `shortcuts::MODS_INFO`),
and File > Info... stays Cmd+I (Ctrl+I). `shortcuts::consume` refuses a shortcut without Shift
while Shift is held, so Cmd+I never opens the mod's window and Cmd+Shift+I never the song's; the
app checks `MODS_INFO` first anyway. Unlike File > Info it needs no song. **Browsers:** Ctrl+Shift+I
reaches the page in Chrome on Windows and opens Mods > Info there (the user's check, 2026-11-30).
Other browsers are not checked and may bind it to their developer tools (Safari on macOS uses
Cmd+Option+I). Brave (via the extension) on macOS: Cmd+Shift+I opens Mods > Info. The page's
`preventDefault` (`index.html` KEYS, which holds `i`) is all it does to keep the key. No other
key was picked. The plugin's editor has no keyboard at all, so it has no shortcut, as for the others.

## 9.4 Random song, links, title, icons and ?skin= (task-326)

The user's requests of 2026-11-27 for the page. Code: `crates/orb-ui/src/web.rs` (the sections
"the address bar and the History API" and "the collections"), `collection.rs` (`Song::can_open`,
`Index::random_song`, `Link`, `with_skin`), `settings.rs` (`Theme::from_query`).

- **Title.** The page's title is `<song> - OpenRB-338`, `<song>* - OpenRB-338` when modified
  (`App::page_title_text`); the native window's stays `OpenRB-338 - <song>` (`App::title_text`).
- **Icons.** `index.html` has the landing page's three tags (`site/index.html`): `img/favicon.svg`,
  `img/favicon-32.png` (32x32) and `img/apple-touch-icon.png`, relative to the page, so any
  sub-path works. `scripts/build-web.sh` copies the three files from `site/img/` into
  `dist/web/img/`; `favicon.ico` is gone.
- **File > Open Random from Collection** (`Cmd::OpenRandom`, `App::web_open_random`; the former
  "Open Collection..." is now "Open from Collection..."). It picks uniformly among the songs
  `Song::can_open` accepts by what the index says, with no download: no read error, the hash
  and size present, and the mod resolves: the built-in kit (`mod_name` "Standard ReBirth"), or a
  non-empty `mod_variants`; with a mods folder of the computer in use (the Mods folder is not
  `/rb-mods/mods`), by that folder's lookup (`App::resolve_mod_file`, once per mod name). It
  avoids the song open (unless it is the only one) and then opens it as the browser's choice
  does (`web_open_song`: the unsaved prompt first, downloads, errors in the dialog).
  In the 2026-11-27 index 104 of 5830 songs name a mod the collection lacks and are never picked.
  Since task-338 the choice is narrower still (section 9.5).
- **The shortcut is Cmd+Shift+Y (Ctrl+Shift+Y elsewhere)**, not the requested Cmd/Ctrl+Option/Alt+O.
  Reasons: on macOS Option+O types a character (the key is "o with stroke"; eframe
  falls back to the physical key, `eframe/src/web/events.rs`, so egui would still see O, but a
  browser or layout may act on the typed character), and Ctrl+Alt is AltGr on Windows and Linux
  layouts (a Polish AltGr+O types "o acute", a plain character that would open a random song).
  A shortcut without Alt cannot have either problem. Y: no binding in Chrome or Safari; Firefox
  (Downloads) and Edge (Collections) bind Ctrl+Shift+Y, and the page asks them to leave it with
  `preventDefault` (`index.html`, only with Shift held, so a plain Ctrl+Y stays the browser's),
  as it does Ctrl+Shift+O (a browser's reserved keys,
  such as Ctrl/Cmd+Shift+R, N, T, W and Q, were avoided). Natively the key is taken and does
  nothing, as Cmd+Shift+O. `shortcuts::consume` is now exact about Alt too (a shortcut without
  Alt is not taken while Alt is held), so Cmd+Alt+O is never Cmd+O. The item shows in the menu and
  in Help > Keyboard Shortcuts on the web only.
- **Links.** `?song=<path in rb-songs, as the index lists it>` (`songs/Folder/Song.rbs`,
  percent-encoded, `/` kept) and `?mod=<path in rb-mods>` (`mods/Mod.rbm`), by themselves or
  together (`collection::Link`; the user's change of 2026-11-27 replaced `?mod-demo=`, which never
  shipped):
  - `?song=S` opens the song with the mod it resolves to;
  - `?song=S&mod=M` opens the song with the mod M of the collection instead (the song opens, M is
    read, then `use_kit`; the song stays unmodified, as the link chose the mod);
  - `?mod=M` alone opens the demo song of M, what Mods > Demo Song opens (`App::demo_song`).

  The index's paths, not raw URLs, so a link survives new commits of the collections.
  - **The address follows the document** (`App::web_nav_frame`, every frame, on the History
    API): when a collection song or a collection mod's demo becomes the document, the link is
    **pushed** (`pushState`, state `{n}` = the entry's number), so Back and Forward go between the
    songs; a local file, a drop, New: the link is removed with `replaceState`, so the bar never
    names a song that is not open. The link is set when the song is open, not when it is asked
    for.
  - **Back and Forward** (`popstate`, `Picked::Popstate`) open the entry's song through the
    normal path (`web_open_link`: the unsaved prompt first for a song); an entry with no link
    is File > New; the entry whose song is open already does nothing. When the song does not open
    (the prompt cancelled, a download failed, a message shown) the browser is sent back to the
    entry it left with `history.go(delta)` (the numbers `n` give the direction), so the bar stays
    true. A `?mod=` link (a demo) downloads the mod first and asks the unsaved question after
    (`Then::Demo`), unlike a song link, which asks first.
  - **The link follows a mod change.** When the mod of an open collection song changes (a Mods
    menu choice, a collection mod chosen, a variant), `&mod=<path>` is set with `replaceState`
    (no history entry), so the link reproduces the song with that mod; when the mod is again the
    one the song resolves to by itself (the first of the index's `mod_variants`, what a link to
    the song opens), `&mod=` is removed. A **mod of the computer** (Choose File... from disk, a
    picked mods folder) has no collection path, so such a link cannot carry it: `mod=` is
    dropped and the link opens the song with its own mod; likewise for the built-in kit chosen
    for a song that resolves to a mod. A demo song's link stays `?mod=M` whatever the kit does.
  - **Loading a link** opens the song once the index is read (`App::web_collection_read`). A
    path the index does not list, a song or mod it could not read, a mod with no demo song, or
    an index that failed to load shows a message in the error box, the link is removed and the
    page is usable.
- **`?skin=classic` / `?skin=modern`.** The page starts in that skin as if View had chosen it, for
  that load only: `Settings::set_theme_for_session` sets the theme and its base, so no save
  writes it; the saved `theme` changes only when the user switches in View. A value that is
  neither is ignored with a console warning. The address bar always names the skin shown: on
  load `?skin=` is set (replaceState) to the actual skin, a View switch replaces it (no history
  entry), and every `?song=` / `?mod=` entry carries it. Parsed by `Theme::from_query`,
  written by `collection::with_skin` (other parameters, as `?debug-panic`, are kept).
- **Tests.** `collection.rs` (`random_picks_only_songs_that_can_open_and_not_the_open_one`,
  `links_parse_and_write`, `the_index_finds_a_song_and_a_mod_by_path`), `settings.rs`
  (`the_skin_parameter_is_read`), `shortcuts.rs` (`an_extra_alt_or_shift_is_not_the_plain_shortcut`,
  `open_random_is_shift_y`), `tests/menu.rs` (`alt_is_exact_and_the_page_title_has_the_song_first`).

**Known limitations** (task-326):
- A Save chosen at the unsaved-changes prompt that then fails does not restore the address bar
  after a Back or Forward.
- A `?mod=` link (a mod's demo song) asks the unsaved-changes question after the mod download,
  not before (`Then::Demo` needs the mod read); a song link asks first.
- A mod of the computer, and the built-in kit chosen for a song that resolves to a mod, cannot
  be named by a link (`&mod=` is dropped).

### 9.4.1 Checked (Brave via the extension, which reports itself as Chrome 157; macOS, 2026-11-27)

A local build with an index of rb-songs and rb-mods (5830 songs, 326 mods), served under
`/OpenRB-338/web/` on a local port, in an own tab, no dialogs:
- Title: `Untitled - OpenRB-338`; after loading `?song=songs/BCBG.rbs` `BCBG.rbs - OpenRB-338`;
  after an edit `meho-ilovetechno2.rbs* - OpenRB-338`.
- A `?song=` link opened the song with its mod (`/rb-mods/mods/redtop2.rbm`). Cmd+Shift+Y opened a
  random song (pushed an entry); Back opened the first song again, Forward the second.
  With the second song modified, Back showed the unsaved prompt; Cancel left the song open and
  the address back on its link.
- `?song=songs%2Fnope.rbs&skin=bogus`: the error box "The link names a song that is not in the
  collection: songs/nope.rbs", the link removed, `?skin=modern` set, the console warning for
  `bogus`.
- `?mod-demo=mods%2F030microdot.rbm` (round 0, now `?mod=`) opened its Demo.rbs (kit `030microdot.rbm`, Untitled).
  View > Classic changed the bar to `skin=classic` with no new entry, and the saved settings then
  hold `theme`.
- The icons: the page's tags are the three above (the extension's tab group replaces the favicon
  with its own marker, so the tab itself could not be compared; the files are served and are the
  landing page's).
- Not checked by an agent: Firefox and Safari (the user's, see the task).

### 9.4.2 Round 1: `?mod=` (Brave via the extension, which reports itself as Chrome 157; macOS, 2026-11-27)

`?mod-demo=` is replaced by `?mod=` (see Links above). Checked on a local build:
- `?song=songs/BCBG.rbs&mod=mods/030microdot.rbm`: the song opened with `030microdot.rbm`
  (BCBG resolves to `redtop2.rbm`), unmodified, no history entry added.
- Mods menu: "707 Mod" set `&mod=mods/Futuregrapher%20707%20Mod.rbm` (replaceState, entry number
  unchanged); "Standard ReBirth" (a kit with no collection path for a song that resolves to a
  mod) removed `&mod=`.
- `?mod=mods/030microdot.rbm` alone opened its Demo.rbs (Untitled, that kit).
- `?song=songs/BCBG.rbs&mod=mods/nope.rbm`: a mod the index does not list showed "The link names a mod
  that is not in the collection: mods/nope.rbm" and the link was removed.
- Not checked: a mod of the computer (the rule above follows from `Link::mod_of_mem_path`, tested
  natively), Firefox and Safari.

### 9.5 Options > Radio Mode and the random choice (task-338)

The user's request of 2026-11-30. Code: `collection.rs` (`PlayFacts`, `Index::random_song`),
`web.rs` (`Radio`, `App::web_toggle_radio`, `App::web_radio_frame`), `menu.rs` (`Cmd::ToggleRadio`,
the Options item). The item is on the page only (native and plugin menus do not have it).

- **The random choice**, for File > Open Random from Collection and radio mode alike, picks
  uniformly among the songs that `Song::can_open` accepts (section 9.4: no read error, a mod that
  resolves) and whose index row says: `mode` is `"song"` (a song in pattern mode has no loop to
  play), `loop_on` is 1 (the user's change: a song with the loop off runs to bar 999), and the
  loop takes 1 to 16 minutes, both bounds in: `loop_bars * 240 / tempo_bpm` seconds (a bar is 4
  beats; the shuffle does not change it) from 60 to 960. A song with no `mode` (a read error)
  is not picked. The loop is the length of what plays in a loop, so a song with a short loop
  and a long tail is skipped too.
- **Counts** (index of 2026-11-30: rb-songs `2dc2afd`, rb-mods `9e138c9`; the filters applied
  in this order, each song counted at the first one it fails): 6493 songs; 0 with a read error;
  31 in pattern mode; 1254 with the loop off; 575 with a loop under 1 minute; 51 over 16
  minutes; 101 whose mod is not in the collection; **4481 can be picked**. The shortest
  eligible loops are `songs/propellerheads.se/2001/2 TID-dust.rbs` (20 bars at 80 bpm, 60.0 s)
  and `songs/propellerheads.se/2001/1 TID-darky.rbs` (30 bars at 120 bpm, 60.0 s).
- **Options > Radio Mode** is a check item with the tooltip "Keep playing random songs.".
  Turning it on opens a random song as File > Open Random from Collection does, with the
  unsaved-changes prompt first: Cancel leaves it off (`App::web_radio_cancelled`; with no song
  that can open, or the index not read, it stays off with the message of Open Random). The song
  is played once its player is ready (the click is the gesture the browser wants for audio).
- **The switch** (task-347 replaced the first build, which compared the position of two frames
  and opened the next song only after the song had wrapped, so the old loop start played until
  the download finished, over a second on a phone). While radio mode is on, the page sends the
  player `Command::StopAtLoopEnd(true)` (orb-player; not a message of the original's; the player
  keeps it for every song it makes current, `Snapshot::stop_at_loop_end` says it is on, and the
  page sends it again when the snapshot disagrees, so a restarted audio player gets it back;
  off when radio mode is off). With it on, `Sequencer::tick` (orb-engine) does not wrap at the
  loop end (the block where `loop_end <= pos < loop_end + inc`, the original's own test): it
  applies the events up to `loop_end - 1`, counts the end (`Snapshot::loop_ends`), halts the
  song (slot 4 on the devices: only their release tails sound) and locates to the loop start,
  so a Play plays the loop again. The song ends at the block that would have wrapped, with no
  sample of the loop start after it; renders with the command off are unchanged. The page sees
  the end as `loop_ends` rising within one player generation (not from sampled positions: a
  locate back to the start, or a frame gap longer than a bar, no longer matter), then opens the
  next song as Open Random opens it; the stop is audible only as the load gap. No second pick
  is made while one is under way (until the document changes, or 60 s pass: a failed
  download). Stop by the user stops as before; Play after the automatic stop plays the same
  song, and the next end switches. Since task-354 this page-driven open is only the fallback:
  the song picked ahead waits in the player, which starts it itself at the loop end (section
  9.5.3).
- **The next song is fetched ahead** (task-347, `App::web_radio_prefetch`, `web_radio_pick`):
  once a song plays with no pick ahead (one try per document), the next random song (not the
  open one) is picked, and the song and its mod (the first of the song's `mod_variants`) are
  downloaded by the same path as an open (`fetch_file`: the Cache API, its LRU record and cap,
  the hash check) but with no download dialog, and written into the memory file system, so the
  later open finds them as read (this works where the page has no Cache API, such as a plain
  `http` address on a phone). The loop end and the skip button open that pick. The mod is the
  one the open will use: the song's INFO name resolved by `resolve_mod_file` (the preferred file
  among those that share the name). A pick whose download is not done yet is opened as any
  other: the open starts its own download of the files still lazy (the prefetch writes the same
  bytes when it finishes; a file it had already written is read from memory). A pick whose
  download failed, or that is the open song by then, is replaced by a fresh random pick made
  then, with the song stopped.
- **A song edited while radio mode is on** is not replaced unasked: at its loop end the status
  line says "Radio Mode keeps this song: it is modified. Save it, or turn Radio Mode off and on,
  for the next one", and the song, stopped at its loop end, stays (Play plays it again). Once
  it is saved (not modified), the next loop end picks. A modified song therefore stops at its
  loop end and radio mode keeps it (the user's review of 2026-11-30).
- **Every open plays** (the user's review of 2026-11-30): while radio mode is on, any song that
  becomes the open document (Open..., Open from Collection..., Open Random from Collection, a
  drop, Back or Forward, a `?song=` link) is played once its values are in, as a radio pick is.
  File > New is not (it has no song). The detection is the document number changing with a
  path (`Radio::seen`, `play_due`).
- **The menu bar while radio mode is on** (`App::radio_indicator`, `Cmd::NextRadio`): at the
  right end, a "Radio Mode" label drawn selected (egui's selection color; the tooltip "Radio Mode
  is on. Click to turn it off.": a click turns radio mode off, as the Options item does) and, to
  its right, the skip button with the tooltip "Next song". The icon is painted (`skip_icon`,
  `skip_shapes`: a bar after two right-pointing triangles, half the bar's height, in the text
  color of the button's state, with the highlight a button has under the pointer): the glyph
  U+23ED is in none of egui's bundled fonts and drew an empty box (the user's review round 2).
  The two are placed from the bar's right edge over the space of the menus (a filled rectangle
  behind them), not after the menus, so they are on the screen at any width; where the menus
  leave no room for the full label, it is "Radio" (`radio_form`: the full form when the menus'
  measured width plus the label, gap and icon fit the bar, else the short one; the menus' width is where the layout's cursor stands after them, not the bar's `min_rect`,
  which `MenuBar::ui` sets as wide as the bar: the first build used it and always chose the
  short form, found in Brave; the test `the_menus_end_at_the_cursor_not_at_the_min_rect` runs a
  real egui menu bar at 1259 points. The unit test of
  `radio_form` uses example widths: at 390 points, menus of 250 and a full form of 150 give the
  short form). The
  skip picks and opens a random song now as a loop-end switch does, except for the edited-song
  rule: a modified song asks the unsaved-changes prompt first (the user asked for the prompt), and
  Cancel keeps the song and radio mode on (`App::web_radio_next`, `web_radio_cancelled`). The bar
  is the same in the classic and the modern skin (it is the app's, drawn above the panel).
- **`radio=true` in the address** (the user's review round 2; it replaces the earlier default of
  not remembering radio mode: links keep it). While radio mode is on the address carries
  `radio=true` after the other parameters (`collection::with_radio`, set each frame by
  `web_nav_frame`, so it follows every new song's `?song=`); turning radio mode off removes it.
  A page loaded with `radio=true` (`collection::radio_param`; only the exact value `true`) turns
  radio mode on once the index is read: with the link's song (`?song=...&radio=true`, `mod` as
  usual), or, when the link names no song, with a random pick. The parameter stays in the
  address while the index loads. Browsers keep the audio suspended until a gesture, so the song
  is queued to play (as the startup sound is, section 4) and plays at the first tap or click;
  until the audio runs, the status line says "Radio Mode: tap anywhere to start"
  (`Radio::hint`). An index that cannot be read shows the error box. A link with `radio=true`
  and a bad song path shows the link's message and radio mode is on with the page's own song.
- **Stop** only stops: no loop end passes, so nothing is picked until Play. Opening a song by
  hand (Open, Open from Collection, a drop, Back) keeps radio mode on; its own loop end
  switches (a song with the loop off or in pattern mode has no loop end, so radio mode waits).
  The title and `?song=` follow each song as for Open Random.
- **Not stored in the settings** (`localStorage`): turning it on opens a song and starts playing,
  which a load must not do on its own; the address (`radio=true`, above) keeps it.
- **Tests.** `collection.rs`: `random_skips_pattern_mode_loop_off_and_lengths` (the cases and the
  bounds, with the index built in the test), `random_picks_only_songs_that_can_open_and_not_the_open_one`
  (the mod), `the_radio_parameter_is_read_and_written`; `orb-player/tests/live.rs`:
  `the_stop_at_the_loop_end_leaves_no_loop_start` (task-347); `wire.rs`: the command and the
  snapshot fields round trip; `menu.rs`
  (`the_radio_indicator_is_short_where_the_menus_leave_no_room`,
  `the_skip_icon_is_two_triangles_and_a_bar_inside_its_button`), `parses_format_1`, `reads_what_orb_web_index_writes`; `tests/web_index.rs`
  (`index_of_a_fixture`: the columns). The switch is checked in Brave (section 9.5.1).

### 9.5.1 Checked (Brave via the extension, which reports itself as Chrome 157; macOS, 2026-11-30)

A local build with an index of rb-songs and rb-mods (6493 songs, 394 mods; the index is 1,134,603
bytes, 478,219 gzipped, 4 columns more than before), served from `http://localhost` (a secure
context), in an own tab:
- Options shows "Radio Mode" (unchecked) under Play Mod Startup Sound. Turning it on opened a
  random song (`Apadravya-HopeSpurtin.rbs`, loop bar 4 for 36 bars at 140 bpm, 61.7 s), and the
  transport played (`playing: true`, ticks advancing). A first build pressed Play before the page
  had made a document of the new song (the frame after the click, with `seen` not set at the
  turn-on), so the song did not play; fixed (`Radio::seen`, and the play waits for the new
  song's values, `Link::adopts_after`).
- The switch: about 2.6 s after the loop end (the poll's first sight) the title was
  `badrain-Dispashion.rbs - OpenRB-338`, playing, tick 48; the address followed
  (`?song=songs/propellerheads.se/2000/1/badrain-Dispashion.rbs`).
- Edited song: a drum step edit marked it modified (`*` in the title); Fast Forward put the
  position 14 bars before the loop end (loop of 154 bars, 130 bpm); at the loop end the song
  looped on (tick 9939 afterwards, still playing) and the status line read "Radio Mode keeps this
  song: it is modified. Save it, or turn Radio Mode off and on, for the next one".
- Cancel: with the modified song, Radio Mode off then on showed "Save changes to ...?"; Escape
  left the item unchecked.
- File > Open Random (Cmd+Shift+Y) three times opened `bLADErUNNER.rbs`, `Discofever.RBS` and
  `Hey Cowgirl.RBS`, not playing (radio mode off).
- Not checked in Brave: a pick with the downloads failing, the other browsers, a hidden tab (the
  UI loop does not run in a hidden tab, so the switch waits until it is shown again).

### 9.5.2 Round 2 checked (Brave via the extension, localhost, 2026-11-30; by the supervisor)

- `?radio=true` picked and loaded a random song, and the status read "Radio Mode: tap anywhere to
  start"; the address kept `radio=true`.
- The painted skip icon rendered (a bar after two triangles) beside the highlighted label.
- Skip on a modified song showed the save prompt; Don't Save loaded the next song
  (`Lillis-Flowerdance.rbs`), which played (the bar went 10 to 12).
- A bug: in a 1259-point window, where the menus take about 200, the label was "Radio" instead of
  "Radio Mode": `ui.min_rect()` of a menu bar is as wide as the bar, so the menus' width came out
  as the whole bar. Fixed with the layout's cursor (above).
- Not emulated: a phone-width window (the browser window will not shrink below its minimum); the
  user checks the phone.

### 9.5.3 A hidden tab, and the switch in the audio thread (task-354)

The user's report (2026-12-01, Brave on desktop, radio mode on, the tab in the background): a
few songs switched, then playback stopped until the tab was shown again.

**Measured (Brave via the extension, which reports itself as Chrome 157; macOS, 2026-12-01).**
A tab the extension drives never becomes hidden (its page stays `visible` and gets 120
animation frames a second, even behind a new tab or a covering popup window), so the pages
measured were popup windows opened from it (`window.open`, same origin): those report `hidden`
and are throttled for real. The app's page was started there through a copy of `index.html` that
says `visible` and turns animation frames into timers until a call ends the pretence and fires
`visibilitychange` (so the app starts, then is the hidden page it really is). The test songs:
four songs of the built-in kit (an 808 pattern at 120 bpm, a loop of 32 bars, 64 s) whose 808
is switched off 0, 3, 8 and 20 bars before the loop end (silent tails of 0, 6, 16 and 40 s), in
a collection index of their own served from localhost. The observed rules:

- **eframe 0.37 runs no frame in a hidden page.** It schedules its loop with `setTimeout(10)`
  instead of `requestAnimationFrame` (`web_runner.rs`), and calls only `App::logic`, never
  `App::ui` (`app_runner.rs`: "The tab is hidden, so we run no egui pass at all"). The app had no
  `logic`, so all of radio mode (`web_radio_frame`, called from `App::ui`) stopped the moment the
  page was hidden: with the build before this task, a hidden page playing `tail00.rbs` stopped at
  its loop end (64 s) and nothing else happened for 130 s; on `visibilitychange` back to visible
  the first frame showed the song stopped at the loop start and the next one opened `tail06.rbs`.
  So the switches the user saw were made while the page was visible [G]. Not measured: which
  window states Brave counts as visible (here the measured covering was of the extension's tab,
  which stayed visible behind a new tab and behind a popup window that covered it).
- **Timers of a hidden page run once a second** (a 100 ms `setInterval` and a chained
  `setTimeout(10)`: 1000 ms gaps; a 1000 ms interval came at 2000 ms). Nothing froze in 15
  minutes hidden, and the page's AudioContext kept running throughout.
- **An audible page is not throttled.** A 440 Hz tone at gain 0.02 lifted the throttling within
  0.2 s (100 ms timers at 100 ms, the chained timeout at 13 to 16 ms), also after 15 minutes
  hidden. When the output went silent (zeros, the context running) the timers stayed
  unthrottled for about 30 s more, then went back to once a second.
- **Below the audible level nothing changes.** A signal of 1 LSB (±1/32768, -90 dBFS) left the
  page throttled; 16 LSB (-66 dBFS) counted as audible (Chromium's audibility threshold is
  about -72 dBFS, `AudioStreamMonitor`; [G] for Brave's build, consistent with these two
  points).
- **After 5 minutes hidden, a long silence gives 10 s gaps.** In the app's hidden page two timer
  gaps of 10.0 and 10.6 s were seen, each in a 40 s silent tail more than 6 minutes after the
  page was hidden, each ending when the next song sounded. Chrome's intensive throttling (once a
  minute) was not seen in 15 minutes.
- **A silent `<audio>` loop (variant c) and a `MediaStreamAudioDestinationNode` played by an
  `<audio>` element with the Media Session set (variant a), both carrying silence,** left the
  page throttled at once a second, as without them.

**The switch in the audio thread.** The song picked ahead (section 9.5, "fetched ahead") is now
sent to the player once its download is done, as the player's waiting song:
`Command::Next { id, song }` (orb-player; not a message of the original's; on the web
`ToWorklet::Next`, built in the worklet from the same recipe as a Load). When
`StopAtLoopEnd` stops the playing song at its loop end, the player starts the waiting song
itself at the end of that engine call (`Audio::start_next`): slot 6 on the stopped song and the
new song made current, as msg 53 does with a stopped current song (`Audio::activate`), then the
play body, as `Command::Play`. So the next call renders the new song from its start, bit for bit
what a Load and a Play queued right after the end would give, with the old song's release tail
filling the rest of its last call (at most 1023 frames) and no silent gap. `Snapshot::
next_started` then holds the waiting song's id (`next_waiting` says one is queued). The page
(`App::web_radio_frame`) sees that id and makes the song the open document as an open does
(`Link::next_started`: the panel made new with the song's values, its kit and tracks, nothing
sent; `App::settle`: the document, the title, the address, the mod's startup sound when the
kit changed), then picks and fetches the next one ahead. `Command::NextClear` drops the waiting
song when radio mode is turned off, when the song is modified, and when another document is
opened; `StopAtLoopEnd(false)` drops it too, and a restarted audio worklet has none (the page
sends it again). Those two commands take a free slot of the garbage queue only when a song
waits (one more while a song is pending, kept for its Play), so without a waiting song they fit
as before; only radio mode sends either. The start itself lets go of the stopped song into the
garbage queue. The page's commands always leave it a free slot (its loads send Stop before
Load); other orders can in principle take the last one while nothing is collected (a Load while
a song plays, then its Play), and then the start waits for a later call (`Audio::start_next`,
a safety net) rather than drop a box in the callback.

The page adopts a started song only while it is still wanted (the review of task-354): if
another document was opened since it was queued, the page keeps that document (its Stop and
Load reach the player after the switch and replace the started song); if the open song was
edited meanwhile, the page loads the edited song into the player again, stopped, and the status
line says radio mode keeps it. Until that Stop and Load apply, the started song is heard: at most
a frame while the page is visible, up to a timer tick (a second, or the 10 s gaps above) while it
is hidden. In both cases the started song's tracks, which the player publishes under its own
generation (`Snapshot::next_generation`), are never taken as the open song's
(`Link::refuse_next`), so Save and the reload keep the open song's tracks. When it adopts the song, the panel's events and the commands
not sent yet, meant for the old song, are dropped rather than sent to the new one. If no song is waiting at the loop end (a slow download, a song that does not
read or whose mod is not at hand, which the page then does not send), the song stops and the page
opens the next one as before. With radio mode off nothing is sent and nothing changes.

**The hidden page.** `App::logic` (orb-ui `app.rs`, wasm only) runs `App::web_hidden_logic`
while the document is hidden: the picked files and downloads that arrived, `web_radio_frame`,
the link's sync, the title and the address, and while radio mode is on a repaint request, so
eframe calls it again at the next timer (once a second, see above).

**Checked** (the same popup method, the build of this task): in 10 minutes hidden, 9 switches,
64.1 s apart (64.8, 128.9, 192.8, 257.0, 320.9, 385.6, 449.5, 513.6 and 577.7 s), the page's
catch-up (console line `OpenRB-338: Radio Mode: NAME started at the loop end`, the title and
`?song=`) within the second of the switch, across the 40 s silent tails and past the 10 s timer
gaps. Shown again, the panel showed the playing song at once (generation 12, unapplied 0). In a
visible tab the switch showed in the first frame after it (tick 17, playing, the generation one
up, with no Stop and Load in between). The variants (a), (b) and (c) of the task are not needed:
the switch does not wait for the page, and the page runs once a second hidden whatever the
output level. Not checked by the agent: a real background tab (the extension cannot make one),
a session of hours, a mod song, Firefox and Safari; the user's long background session in Brave
is task-354's last check.

**Tests.** `orb-player/tests/live.rs`: `the_waiting_song_starts_at_the_loop_end_with_no_gap`
(the switch against a Load and a Play after the end, bit for bit; the new song sounds in the
next call), `without_a_waiting_song_or_the_stop_nothing_changes` (no waiting song, one
dropped by NextClear, and the stop off: the renders of before),
`the_waiting_song_starts_with_the_garbage_queue_at_its_floor`,
`a_stop_or_a_load_while_a_song_waits_keeps_it`, `next_clear_with_a_pending_song`;
`orb-ui/tests/radio_next.rs`: `a_started_waiting_song_drops_what_the_old_song_did_not_send`,
`a_refused_waiting_song_leaves_the_open_songs_tracks`
(`Link::next_started`; `web.rs` is wasm-only, so its race checks have no native test);
`wire.rs`: `next_round_trip`, the snapshot's new fields and `NextClear` in the round trips.
