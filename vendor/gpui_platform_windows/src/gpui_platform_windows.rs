#![cfg(target_os = "windows")]

mod clipboard;
mod destination_list;
mod dialog;
mod direct_manipulation;
mod direct_write;
mod dispatcher;
mod display;
mod drag_out;
mod events;
mod graphics;
mod keyboard;
mod native_views;
mod pictures;
mod platform;
mod system_notifications;
mod system_settings;
mod util;
mod vsync;
mod window;
mod wrapper;

pub(crate) use clipboard::*;
pub(crate) use destination_list::*;
pub(crate) use direct_write::*;
pub(crate) use dispatcher::*;
pub(crate) use display::*;
pub(crate) use drag_out::*;
pub(crate) use events::*;
pub(crate) use keyboard::*;
pub(crate) use native_views::*;
pub(crate) use platform::*;
pub(crate) use system_notifications::*;
pub(crate) use system_settings::*;
pub(crate) use util::*;
pub(crate) use vsync::*;
pub(crate) use window::*;
pub(crate) use wrapper::*;

pub use native_views::{CompositedView, ViewHost, ViewMouse};
pub use clipboard::try_write_to_clipboard;
pub use drag_out::{
    Carried, DragContent, DragOffer, carry_drags_with, drag_data, memory_medium, offer_drag,
};
pub use pictures::{Picture, take_picture};
pub use platform::WindowsPlatform;

pub(crate) use windows::Win32::Foundation::HWND;
