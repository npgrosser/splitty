//! The Android app: a client of remote hosts with an SSH client of its own. It
//! shows the desktop app's workspace, one pane at a time in a small window.
#[cfg(target_os = "android")]
mod activity;
pub mod app;
pub mod connector;
pub mod device_key;
pub mod forwards;
#[cfg(target_os = "android")]
mod key_store;
pub mod lock;
pub mod ssh;
pub mod store;

/// Prepares GPUI for the app's window.
pub fn init(cx: &mut gpui_kit::App) {
    splitty_gpui::init(cx);
}

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: android_activity::AndroidApp) {
    use gpui_kit::{AppContext as _, WindowOptions};
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("splitty"),
    );
    std::panic::set_hook(Box::new(|panic| log::error!("{panic}")));
    let Some(directory) = app.internal_data_path() else {
        log::error!("the app has no private directory");
        return;
    };
    // Android sets no HOME; configuration paths of the shared crates use it.
    std::env::set_var("HOME", &directory);
    let activity = match activity::Activity::new(app.clone()) {
        Ok(activity) => activity,
        Err(error) => {
            log::error!("the app's activity is missing: {error:#}");
            return;
        }
    };
    let keys = key_store::AndroidKeyStore::new(activity.clone());
    let lock = lock::Lock::new(Box::new(activity.clone()), lock::boot_time);
    gpui_platform_android::init(app);
    let platform = gpui_platform_android::current_platform(false);
    gpui_kit::Application::with_platform(platform)
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            init(cx);
            let store = store::Store::new(directory);
            let opening = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let notice = Box::new(activity);
                let app =
                    cx.new(|cx| app::Mobile::new(store, Box::new(keys), lock, notice, window, cx));
                let (back, handle, context) =
                    (app.downgrade(), window.window_handle(), cx.to_async());
                gpui_platform_android::on_back(move || {
                    let back = back.clone();
                    let gone = context.clone().update_window(handle, |_, window, cx| {
                        back.update(cx, |app, cx| app.go_back(window, cx))
                    });
                    if let Err(error) = gone {
                        log::warn!("back without a window: {error:#}");
                    }
                });
                app
            });
            cx.spawn(async move |_| {
                if let Err(error) = opening.await {
                    log::error!("no window: {error:#}");
                }
            })
            .detach();
            cx.activate(true);
        });
}
