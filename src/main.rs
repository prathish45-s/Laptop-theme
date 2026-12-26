#![windows_subsystem = "windows"]
#![deny(unsafe_code)]
mod anim;
mod config;
mod log;
#[allow(unsafe_code)]
#[path = "win32/mod.rs"]
mod win32;

fn main() {
    win32::run();
}
