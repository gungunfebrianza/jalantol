use anyhow::Result;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tao::{
    event::{Event, StartCause},
    event_loop::{ControlFlow, EventLoopBuilder},
};
use tray_icon::{
    Icon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem},
};

pub(crate) fn road_icon() -> Result<Icon> {
    let mut rgba = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32i32 {
        for x in 0..32i32 {
            let d = (2 * x - 31).abs();
            let color = if (5..27).contains(&y) && (d - (y * 2 / 3 + 2)).abs() <= 2 {
                [255, 255, 255, 255]
            } else if d == 1 && (6..27).contains(&y) && y % 7 < 4 {
                [255, 204, 98, 255]
            } else if d + (2 * y - 31).abs() > 54 {
                [0, 0, 0, 0]
            } else {
                [7, 88, 71, 255]
            };
            rgba.extend(color);
        }
    }
    Ok(Icon::from_rgba(rgba, 32, 32)?)
}

pub fn run(
    folder: PathBuf,
    url: String,
    paused: Arc<AtomicBool>,
    stop: impl FnOnce() + 'static,
) -> Result<()> {
    let mut stop = Some(stop);
    let events = EventLoopBuilder::<MenuEvent>::with_user_event().build();
    #[cfg(target_os = "macos")]
    let events = {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        let mut events = events;
        events.set_activation_policy(ActivationPolicy::Accessory);
        events
    };
    let proxy = events.create_proxy();
    MenuEvent::set_event_handler(Some(move |event| {
        let _ = proxy.send_event(event);
    }));
    let browser = MenuItem::new("Open in browser", true, None);
    let directory = MenuItem::new("Open shared folder", true, None);
    let pause = MenuItem::new("Pause new requests", true, None);
    let quit = MenuItem::new("Stop sharing and quit", true, None);
    let menu = Menu::new();
    menu.append_items(&[&browser, &directory, &pause, &quit])?;
    let mut builder = Some(
        TrayIconBuilder::new()
            .with_icon(road_icon()?)
            .with_menu(Box::new(menu))
            .with_tooltip("Jalantol"),
    );
    // macOS requires construction after the main event loop has started.
    let mut icon = None;
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => match builder.take().unwrap().build() {
                Ok(tray) => icon = Some(tray),
                Err(e) => {
                    eprintln!("Could not start tray: {e}");
                    *flow = ControlFlow::ExitWithCode(1);
                }
            },
            Event::UserEvent(item) => {
                if item.id == quit.id() {
                    paused.store(true, Ordering::Release);
                    if let Some(stop) = stop.take() {
                        stop();
                    }
                    icon.take();
                    *flow = ControlFlow::Exit;
                } else if item.id == pause.id() {
                    let was_paused = paused.fetch_xor(true, Ordering::AcqRel);
                    pause.set_text(if was_paused {
                        "Pause new requests"
                    } else {
                        "Resume sharing"
                    });
                } else if item.id == browser.id() {
                    if let Err(e) = open::that(&url) {
                        eprintln!("Open {url} manually: {e}")
                    }
                } else if item.id == directory.id()
                    && let Err(e) = open::that(&folder)
                {
                    eprintln!("Could not open folder: {e}")
                }
            }
            _ => {}
        }
    })
}
