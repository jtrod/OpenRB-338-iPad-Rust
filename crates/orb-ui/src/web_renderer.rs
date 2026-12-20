//! The web page's renderer (task-360, task-362, `docs/web.md` section 7.7): the query that
//! forces WebGL2, the start error's text, the texture limit the page asks the device for, the
//! canvas's largest CSS size under it, the text of a wgpu error and of a lost WebGPU device
//! (task-363), and the WebGL2 fallback's choice, its address and its switches (task-374). Plain
//! functions, tested natively; `web.rs` uses them.
//!
//! eframe draws the page with wgpu. egui-wgpu asks for WebGPU and WebGL2 and drops WebGPU when
//! `navigator.gpu.requestAdapter()` gives no adapter
//! (`wgpu::util::new_instance_with_webgpu_detection`), so a browser with `navigator.gpu` but no
//! adapter draws with WebGL2 by itself.

/// Whether `query` (`?skin=modern&webgl`, with or without the `?`) has the parameter `webgl`:
/// the page asks wgpu for its GL backend only (WebGL2), for the checks on a browser that has
/// WebGPU.
pub fn webgl_param(query: &str) -> bool {
    query
        .trim_start_matches('?')
        .split('&')
        .any(|p| p == "webgl" || p.starts_with("webgl="))
}

/// The texts of wgpu's errors for a browser that gives the page no renderer: no WebGPU or
/// WebGL2 context for the canvas (wgpu-core's
/// `CreateSurfaceError::FailedToCreateSurfaceForAnyBackend`) or no adapter (wgpu-types'
/// `RequestAdapterError::NotFound`).
const NO_RENDERER: [&str; 2] = [
    "Failed to create surface for any enabled backend",
    "No suitable graphics adapter found",
];

/// The text of the page's error box when eframe could not start (`error` is eframe's). Without
/// a renderer it says the browser gives the page neither WebGPU nor WebGL2; any other error is
/// shown as the renderer's start failure.
pub fn start_error(error: &str) -> String {
    if NO_RENDERER.iter().any(|t| error.contains(t)) {
        format!(
            "this browser cannot draw the panel: it gives the page neither WebGPU nor WebGL2 \
             (is hardware acceleration off?).\n\n{error}"
        )
    } else {
        format!("the page could not start its renderer: {error}")
    }
}

/// The largest texture side egui-wgpu 0.37 asks every device for
/// (`WgpuSetupCreateNew::without_display_handle`, src/setup.rs: 8192, for 4k+ displays). An
/// adapter that has less would fail `request_device` with it.
pub const EGUI_TEXTURE_LIMIT: u32 = 8192;

/// The value of the query's `max-texture=N` (for the checks: a lower texture limit than the
/// adapter's), when it is a whole number of at least 64.
pub fn max_texture_param(query: &str) -> Option<u32> {
    query
        .trim_start_matches('?')
        .split('&')
        .find_map(|p| p.strip_prefix("max-texture="))
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|&n| n >= 64)
}

/// The largest texture side the page asks the device for: egui-wgpu's 8192, but no more than
/// the adapter's `max_texture_dimension_2d` (so a GPU with 4096 starts instead of failing), and
/// no more than the query's `max-texture=N`.
pub fn texture_limit(adapter: u32, query: &str) -> u32 {
    let limit = EGUI_TEXTURE_LIMIT.min(adapter);
    max_texture_param(query).map_or(limit, |n| limit.min(n))
}

/// The canvas's largest CSS size (both sides, in CSS pixels) at `dpr` device pixels per CSS
/// pixel, so that its drawing buffer, the surface texture eframe sizes to the CSS size times
/// the DPR, stays within `limit` (one pixel to spare for the browser's rounding).
pub fn canvas_max_css(limit: u32, dpr: f64) -> f64 {
    let dpr = if dpr.is_finite() && dpr > 0.0 {
        dpr
    } else {
        1.0
    };
    ((f64::from(limit) - 1.0) / dpr).floor().max(1.0)
}

/// The larger of two texture sizes (width, height): by the longer side, then by the area.
pub fn larger(a: [u32; 2], b: [u32; 2]) -> [u32; 2] {
    let key = |s: [u32; 2]| (s[0].max(s[1]), u64::from(s[0]) * u64::from(s[1]));
    if key(b) > key(a) { b } else { a }
}

/// The text of the page's error box for a wgpu error no error scope caught (the device's
/// uncaptured error handler): the panel may not be drawn after it.
pub fn uncaptured_error(error: &str) -> String {
    format!(
        "The panel's renderer reported an error, so the panel may not be drawn. The browser's \
         console has the details.\n\n{}\n\nReload the page to start again.",
        error.trim_end()
    )
}

/// The text of the page's error box for a lost WebGPU device (task-363; the device's lost
/// callback, `web::device_lost`): the context-lost box's words (index.html), and the browser's
/// message under them when it gave one.
pub fn device_lost(message: &str) -> String {
    let text = "The browser lost the page's graphics (its GPU process stopped or was reset), so \
                the panel cannot be drawn. Reload the page to start again.";
    match message.trim() {
        "" => text.to_string(),
        m => format!("{text}\n\n{m}"),
    }
}

/// The `localStorage` key of the renderer the fallback chose for this browser (task-374): its
/// value is [`remembered_text`]'s.
pub const RENDERER_KEY: &str = "/OpenRB-338/renderer";

/// How the page chose its renderer (task-374).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// WebGPU, else WebGL2 (egui-wgpu's default): the automatic fallback can switch to WebGL2.
    Auto,
    /// WebGL2, asked for by `?webgl`.
    Webgl,
    /// WebGL2, chosen by the fallback: remembered in `localStorage`, or `?webgl=fallback` (the
    /// fallback's reload); the reason the fallback gave (empty when not known).
    Fallback(String),
}

impl Choice {
    /// The renderer is WebGL2 only (wgpu's GL backend).
    pub fn webgl_only(&self) -> bool {
        *self != Choice::Auto
    }

    /// `state`'s `rendererChoice`: `auto`, `webgl` or `fallback`.
    pub fn name(&self) -> &'static str {
        match self {
            Choice::Auto => "auto",
            Choice::Webgl => "webgl",
            Choice::Fallback(_) => "fallback",
        }
    }
}

/// Whether `query` has the parameter `webgpu` (task-374): the remembered fallback is cleared,
/// and the page starts with WebGPU, else WebGL2.
pub fn webgpu_param(query: &str) -> bool {
    query
        .trim_start_matches('?')
        .split('&')
        .any(|p| p == "webgpu" || p.starts_with("webgpu="))
}

/// The text kept under [`RENDERER_KEY`]: `webgl`, a new line and the fallback's reason.
pub fn remembered_text(reason: &str) -> String {
    format!("webgl\n{}", reason.trim())
}

/// The reason in a remembered value ([`remembered_text`]), or none when the value does not
/// choose WebGL2.
pub fn remembered_reason(value: &str) -> Option<String> {
    let (head, reason) = value.split_once('\n').unwrap_or((value, ""));
    (head.trim() == "webgl").then(|| reason.trim().to_string())
}

/// The page's renderer choice from its `query` and the remembered value (none: no key, or no
/// storage). `?webgl=fallback` is the fallback's reload and `?webgl` the user's; `?webgpu`
/// ignores the remembered value (the page clears it); else a remembered WebGL2 is the
/// fallback's.
pub fn choice(query: &str, remembered: Option<&str>) -> Choice {
    let q = query.trim_start_matches('?');
    if q.split('&').any(|p| p == "webgl=fallback") {
        let reason = remembered.and_then(remembered_reason).unwrap_or_default();
        return Choice::Fallback(reason);
    }
    if webgl_param(query) {
        return Choice::Webgl;
    }
    if webgpu_param(query) {
        return Choice::Auto;
    }
    match remembered.and_then(remembered_reason) {
        Some(r) => Choice::Fallback(r),
        None => Choice::Auto,
    }
}

/// The address the fallback loads (`href`, the page's whole address): the same, with
/// `webgl=fallback` added to the query (any `webgl`, `webgpu` and `debug-webgpu-fail` dropped),
/// so the new page draws with WebGL2 even when the browser did not keep the choice. A WebGL2
/// page never falls back, so there is no reload loop.
pub fn fallback_url(href: &str) -> String {
    let (rest, hash) = match href.find('#') {
        Some(i) => href.split_at(i),
        None => (href, ""),
    };
    let (base, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut params: Vec<&str> = query
        .split('&')
        .filter(|p| {
            let name = p.split('=').next().unwrap_or("");
            !p.is_empty() && !matches!(name, "webgl" | "webgpu" | "debug-webgpu-fail")
        })
        .collect();
    params.push("webgl=fallback");
    format!("{base}?{}{hash}", params.join("&"))
}

/// What `?debug-webgpu-fail` simulates, on WebGPU only (task-374, the fallback's test).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugFail {
    /// An uncaptured error at the start (a texture over the limit, as `?debug-gpu-error`): the
    /// default.
    Error,
    /// The device destroyed 1 s after it is made.
    Lost,
    /// The device asks for a larger texture limit than the adapter has, so eframe's start
    /// fails.
    Start,
}

/// The query's `debug-webgpu-fail[=error|lost|start]` (none: not given, or another value).
pub fn debug_fail_param(query: &str) -> Option<DebugFail> {
    query
        .trim_start_matches('?')
        .split('&')
        .find_map(|p| match p {
            "debug-webgpu-fail" | "debug-webgpu-fail=" | "debug-webgpu-fail=error" => {
                Some(DebugFail::Error)
            }
            "debug-webgpu-fail=lost" => Some(DebugFail::Lost),
            "debug-webgpu-fail=start" => Some(DebugFail::Start),
            _ => None,
        })
}

/// Whether eframe's start error falls back to WebGL2: the page was not WebGL2 only
/// (`webgl_only`), wgpu chose a WebGPU adapter (`webgpu_adapter`: its device or surface failed;
/// without one, WebGPU had no adapter and the failed start was WebGL2's or found none), and the
/// automatic fallback is on (`auto`).
pub fn start_falls_back(webgl_only: bool, webgpu_adapter: bool, auto: bool) -> bool {
    !webgl_only && webgpu_adapter && auto
}

/// How long after the panel is first drawn whole (the loading screen gone) a WebGPU failure
/// still counts as the start's, in ms: the automatic fallback switches to WebGL2 within it, and
/// the error box offers the switch after it.
pub const START_WINDOW_MS: f64 = 10_000.0;

/// Whether a failure at `now` (ms) is in the start window: before the panel was drawn whole
/// (`loaded_at` none), or within [`START_WINDOW_MS`] after.
pub fn in_start_window(loaded_at: Option<f64>, now: f64) -> bool {
    loaded_at.is_none_or(|t| now - t <= START_WINDOW_MS)
}

/// The text of the renderer error box's note when the page falls back by itself (shown while
/// the page reloads).
pub fn switching_text(reason: &str) -> String {
    format!(
        "WebGPU failed while the page started, so the page switches to compatibility mode \
         (WebGL) and reloads. Add ?webgpu to the address to try WebGPU again.\n\n{}",
        reason.trim_end()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_follows_the_query_then_the_remembered_value() {
        let r = remembered_text("wgpu error: Vulkan Error\n");
        assert_eq!(r, "webgl\nwgpu error: Vulkan Error");
        assert_eq!(choice("", None), Choice::Auto);
        assert_eq!(choice("?skin=modern", Some("")), Choice::Auto);
        assert_eq!(choice("?webgl", None), Choice::Webgl);
        assert_eq!(choice("?webgl", Some(&r)), Choice::Webgl);
        let fallback = Choice::Fallback("wgpu error: Vulkan Error".into());
        assert_eq!(choice("", Some(&r)), fallback);
        assert_eq!(choice("?webgl=fallback", Some(&r)), fallback);
        // the storage did not keep it: still WebGL2, so no loop
        assert_eq!(
            choice("?a&webgl=fallback", None),
            Choice::Fallback(String::new())
        );
        assert_eq!(choice("?webgpu", Some(&r)), Choice::Auto);
        assert_eq!(choice("", Some("webgpu")), Choice::Auto);
        assert_eq!(choice("", Some("webgl")), Choice::Fallback(String::new()));
        assert!(!Choice::Auto.webgl_only());
        assert!(Choice::Webgl.webgl_only() && fallback.webgl_only());
        assert_eq!(
            [Choice::Auto.name(), Choice::Webgl.name(), fallback.name()],
            ["auto", "webgl", "fallback"]
        );
        assert!(webgpu_param("?skin=modern&webgpu"));
        assert!(!webgpu_param("?webgpu2"));
    }

    #[test]
    fn the_fallback_reload_adds_webgl_fallback_and_keeps_the_rest() {
        assert_eq!(
            fallback_url("https://x.org/app/"),
            "https://x.org/app/?webgl=fallback"
        );
        assert_eq!(
            fallback_url("https://x.org/app/?song=a&webgpu&debug-webgpu-fail=lost#top"),
            "https://x.org/app/?song=a&webgl=fallback#top"
        );
        assert_eq!(
            fallback_url("http://h/?webgl=fallback"),
            "http://h/?webgl=fallback"
        );
        // the new page is WebGL2 only, with or without the remembered choice
        let u = fallback_url("http://h/?skin=classic");
        assert!(choice(&u[u.find('?').unwrap()..], None).webgl_only());
    }

    #[test]
    fn debug_fail_modes() {
        assert_eq!(
            debug_fail_param("?debug-webgpu-fail"),
            Some(DebugFail::Error)
        );
        assert_eq!(
            debug_fail_param("a&debug-webgpu-fail=lost"),
            Some(DebugFail::Lost)
        );
        assert_eq!(
            debug_fail_param("?debug-webgpu-fail=start"),
            Some(DebugFail::Start)
        );
        assert_eq!(debug_fail_param("?debug-webgpu-fail=x"), None);
        assert_eq!(debug_fail_param("?debug-gpu-error"), None);
    }

    #[test]
    fn only_a_webgpu_adapters_start_error_falls_back() {
        assert!(start_falls_back(false, true, true));
        // WebGPU had no adapter, so WebGL2 (or nothing) failed: the start error box
        assert!(!start_falls_back(false, false, true));
        // WebGL2 only (`?webgl`, the fallback's page): never again
        assert!(!start_falls_back(true, true, true));
        assert!(!start_falls_back(true, false, true));
        // `?debug-gpu-error`, `?debug-device-lost`: their boxes
        assert!(!start_falls_back(false, true, false));
    }

    #[test]
    fn the_start_window_ends_ten_seconds_after_the_panel_is_drawn() {
        assert!(in_start_window(None, 1e9));
        assert!(in_start_window(Some(1000.0), 11_000.0));
        assert!(!in_start_window(Some(1000.0), 11_001.0));
    }

    #[test]
    fn the_switching_note_keeps_the_reason() {
        let t = switching_text("Vulkan Error\n");
        assert!(t.starts_with("WebGPU failed while the page started"), "{t}");
        assert!(t.ends_with("\n\nVulkan Error"), "{t}");
    }

    #[test]
    fn webgl_is_a_parameter_of_its_own() {
        assert!(webgl_param("?webgl"));
        assert!(webgl_param("?skin=modern&webgl"));
        assert!(webgl_param("webgl=1"));
        assert!(!webgl_param(""));
        assert!(!webgl_param("?skin=webgl"));
        assert!(!webgl_param("?webgl2"));
    }

    #[test]
    fn no_surface_or_no_adapter_says_the_browser_cannot_draw() {
        for e in [
            "failed to create wgpu surface: Failed to create surface for any enabled backend: \
             {Gl: InstanceError { message: \"canvas.getContext() returned null\" }}",
            "No suitable graphics adapter found; noop not explicitly enabled",
        ] {
            let t = start_error(e);
            assert!(t.starts_with("this browser cannot draw the panel: "), "{t}");
            assert!(t.ends_with(e), "{t}");
        }
    }

    #[test]
    fn another_error_is_the_renderer_start_failure() {
        let e = "wgpu error: Parent device is lost";
        assert_eq!(
            start_error(e),
            format!("the page could not start its renderer: {e}")
        );
    }

    #[test]
    fn the_texture_limit_is_eguis_unless_the_adapter_or_the_query_has_less() {
        assert_eq!(texture_limit(16384, ""), 8192);
        assert_eq!(texture_limit(8192, "?webgl"), 8192);
        assert_eq!(texture_limit(4096, ""), 4096);
        assert_eq!(texture_limit(16384, "?webgl&max-texture=2048"), 2048);
        assert_eq!(texture_limit(4096, "?max-texture=6000"), 4096);
        // not a number, or too small: ignored
        assert_eq!(texture_limit(16384, "?max-texture=big"), 8192);
        assert_eq!(texture_limit(16384, "?max-texture=8"), 8192);
        assert_eq!(max_texture_param("max-texture=1000"), Some(1000));
        assert_eq!(max_texture_param("?xmax-texture=1000"), None);
    }

    #[test]
    fn the_canvas_buffer_stays_within_the_limit() {
        for (limit, dpr) in [
            (8192, 1.0),
            (8192, 2.625),
            (4096, 3.5),
            (2048, 2.0),
            (2048, 1.25),
        ] {
            let css = canvas_max_css(limit, dpr);
            // eframe's buffer is the CSS size times the DPR, rounded
            assert!(
                (css * dpr).round() < f64::from(limit),
                "{limit} {dpr} {css}"
            );
            assert!(
                ((css + 1.0) * dpr).round() >= f64::from(limit) - 1.0,
                "{limit} {dpr}"
            );
        }
        assert_eq!(canvas_max_css(2048, 2.0), 1023.0);
        assert_eq!(canvas_max_css(2048, 0.0), 2047.0);
        assert_eq!(canvas_max_css(2048, f64::NAN), 2047.0);
    }

    #[test]
    fn the_larger_texture_has_the_longer_side() {
        assert_eq!(larger([0, 0], [10, 20]), [10, 20]);
        assert_eq!(larger([4000, 10], [3000, 3000]), [4000, 10]);
        assert_eq!(larger([3000, 2000], [2000, 3000]), [3000, 2000]);
        assert_eq!(larger([3000, 2000], [3000, 2500]), [3000, 2500]);
    }

    #[test]
    fn an_uncaptured_error_names_the_renderer_and_keeps_the_text() {
        let e = "Validation Error\n\nCaused by:\n  In Device::create_texture\n";
        let t = uncaptured_error(e);
        assert!(
            t.starts_with("The panel's renderer reported an error"),
            "{t}"
        );
        assert!(
            t.contains("Caused by:\n  In Device::create_texture\n\nReload"),
            "{t}"
        );
    }

    #[test]
    fn a_lost_device_says_so_and_keeps_the_browsers_message() {
        let t = device_lost("");
        assert!(t.starts_with("The browser lost the page's graphics"), "{t}");
        assert!(t.ends_with("Reload the page to start again."), "{t}");
        assert_eq!(device_lost(" \n"), t);
        assert_eq!(
            device_lost("Device was destroyed."),
            format!("{t}\n\nDevice was destroyed.")
        );
    }
}
