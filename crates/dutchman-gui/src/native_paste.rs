//! Preserve native paste shortcuts even when the clipboard contains files rather than text.
//! egui-winit otherwise consumes the shortcut without emitting a Paste event.
use std::sync::{Arc, Mutex, OnceLock};

use eframe::egui;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::WindowId;

pub(crate) fn editing(ctx: &egui::Context) -> bool {
    ctx.memory(|memory| memory.focused())
        .is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some())
}

pub(crate) fn take(ctx: &egui::Context) -> bool {
    ctx.data_mut(|data| data.remove_temp::<bool>(egui::Id::new("native_paste")))
        .unwrap_or(false)
}

pub(crate) fn request(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("native_paste"), true));
    ctx.request_repaint();
}

/// Keeps the error eframe stops with. In an event loop of our own it only logs that error, so
/// without this a window that can't open would look like one the user closed.
struct StopReason(Mutex<Option<String>>);
static STOP_REASON: StopReason = StopReason(Mutex::new(None));

impl StopReason {
    fn take(&self) -> Option<String> {
        self.0.lock().ok().and_then(|mut reason| reason.take())
    }
}

impl log::Log for StopReason {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() == log::Level::Error && metadata.target().starts_with("eframe")
    }
    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let text = record.args().to_string();
        if let Some(reason) = text.strip_prefix("Exiting because of error: ") {
            if let Ok(mut kept) = self.0.lock() {
                kept.get_or_insert_with(|| reason.to_owned());
            }
        }
    }
    fn flush(&self) {}
}

/// What the finished event loop means: a stop reason or a window that never came is an error.
fn outcome(reason: Option<String>, opened: bool) -> eframe::Result {
    let reason = match (reason, opened) {
        (Some(reason), _) => reason,
        (None, true) => return Ok(()),
        (None, false) => crate::i18n::text(
            crate::i18n::Locale::default(),
            crate::i18n::Text::StartupNoWindow,
        )
        .to_owned(),
    };
    Err(eframe::Error::AppCreation(reason.into()))
}

/// Runs eframe with a shortcut bridge; the renderer and all other events stay with eframe.
pub fn run(
    app_name: &str,
    mut options: eframe::NativeOptions,
    creator: eframe::AppCreator<'_>,
) -> eframe::Result {
    if log::set_logger(&STOP_REASON).is_ok() {
        log::set_max_level(log::LevelFilter::Error);
    }
    let mut builder = EventLoop::<eframe::UserEvent>::with_user_event();
    if let Some(hook) = options.event_loop_builder.take() {
        hook(&mut builder);
    }
    let event_loop = builder.build()?;
    let context = Arc::new(OnceLock::new());
    let shared = context.clone();
    let inner = eframe::create_native(
        app_name,
        options,
        Box::new(move |cc| {
            let _ = shared.set(cc.egui_ctx.clone());
            creator(cc)
        }),
        &event_loop,
    );
    let mut app = Bridge {
        inner,
        context,
        modifiers: ModifiersState::empty(),
    };
    event_loop.run_app(&mut app)?;
    outcome(STOP_REASON.take(), app.context.get().is_some())
}

struct Bridge<'a> {
    inner: eframe::EframeWinitApplication<'a>,
    context: Arc<OnceLock<egui::Context>>,
    modifiers: ModifiersState,
}

fn is_paste(key: &Key, modifiers: ModifiersState) -> bool {
    let command = if cfg!(target_os = "macos") {
        modifiers.super_key()
    } else {
        modifiers.control_key()
    };
    (command && matches!(key, Key::Character(text) if text.eq_ignore_ascii_case("v")))
        || (modifiers.shift_key() && *key == Key::Named(NamedKey::Insert))
}

impl ApplicationHandler<eframe::UserEvent> for Bridge<'_> {
    fn window_event(&mut self, event_loop: &ActiveEventLoop, window: WindowId, event: WindowEvent) {
        match &event {
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::Focused(false) => self.modifiers = ModifiersState::empty(),
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && !event.repeat
                    && is_paste(&event.logical_key, self.modifiers) =>
            {
                if let Some(ctx) = self.context.get().filter(|ctx| !editing(ctx)) {
                    request(ctx);
                    return;
                }
            }
            _ => {}
        }
        self.inner.window_event(event_loop, window, event);
    }
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.inner.resumed(event_loop);
    }
    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        self.inner.suspended(event_loop);
    }
    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        self.inner.exiting(event_loop);
    }
    fn memory_warning(&mut self, event_loop: &ActiveEventLoop) {
        self.inner.memory_warning(event_loop);
    }
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.inner.about_to_wait(event_loop);
    }
    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        self.inner.new_events(event_loop, cause);
    }
    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: eframe::UserEvent) {
        self.inner.user_event(event_loop, event);
    }
    fn device_event(&mut self, event_loop: &ActiveEventLoop, device: DeviceId, event: DeviceEvent) {
        self.inner.device_event(event_loop, device, event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_window_that_cannot_open_is_an_error_with_eframes_reason() {
        use log::Log;
        let kept = StopReason(Mutex::new(None));
        let log = |target: &str, level, text: &str| {
            kept.log(
                &log::Record::builder()
                    .target(target)
                    .level(level)
                    .args(format_args!("{text}"))
                    .build(),
            );
        };
        let stop = "Exiting because of error: no OpenGL here";
        log("wgpu", log::Level::Error, stop);
        log("eframe::native::run", log::Level::Warn, stop);
        log("eframe::native::run", log::Level::Error, "Failed to save");
        assert_eq!(kept.take(), None);
        log("eframe::native::run", log::Level::Error, stop);
        let error = outcome(kept.take(), false).unwrap_err().to_string();
        assert!(error.contains("no OpenGL here"), "{error}");
        assert_eq!(kept.take(), None);

        assert!(outcome(None, true).is_ok());
        assert!(outcome(None, false).is_err());
        assert!(outcome(Some("lost the graphics card".into()), true).is_err());
    }
    #[test]
    fn native_paste_shortcut_is_queued_once_even_without_clipboard_text() {
        let ctx = egui::Context::default();
        let modifiers = if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            ModifiersState::CONTROL
        };
        assert!(is_paste(&Key::Character("v".into()), modifiers));
        assert!(!is_paste(
            &Key::Character("v".into()),
            ModifiersState::empty()
        ));
        request(&ctx);
        assert!(take(&ctx));
        assert!(!take(&ctx));
    }
}
