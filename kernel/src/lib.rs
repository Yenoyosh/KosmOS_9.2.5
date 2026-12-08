#![cfg_attr(not(test), no_std)]
#![feature(abi_x86_interrupt)]
extern crate alloc;

pub mod acpi;
pub mod ahci;
pub mod aml;
pub mod batteryhandle;
pub mod browser;
pub mod chatgpt_compat;
pub mod browser_text;
pub mod dom;
pub mod html_parser;
pub mod css;
pub mod browser_engine;
pub mod image_decode;
pub mod wallpaper;
pub mod boot_metrics;
pub mod browser_images;
pub mod image_present;
pub mod kosmjs;
pub mod cookies;
pub mod bootscreen;
pub mod console;
pub mod gdt;
pub mod hsh;
pub mod hid_mouse;
pub mod cpuhandle;
pub mod input;
pub mod icons;
pub mod interrupts;
pub mod keyboard;
pub mod keyboard_numpad;
pub mod snddrv;
pub mod mouse;
pub mod modern_font;
pub mod ui_font;
pub mod terminal_font;
pub mod networkhandle;
pub mod ntwdrv;
pub mod pci;
pub mod futro_gpu;
pub mod zip_extract;
pub mod paging;
pub mod setup;
pub mod setup_visual;
pub mod protect;
pub mod ramhandle;
pub mod rndm;
pub mod shell;
pub mod ts_lang;
pub mod smp;
pub mod spinlock;
pub mod storage;
pub mod scrndrv;
pub mod sync;
pub mod text;
pub mod thermal;
pub mod tls_clock;
pub mod tls_entropy;
pub mod tls_transport;
pub mod https;
pub mod updater;
pub mod tic_tac_toe;
pub mod usb_legacy;
pub mod usb_hid;
pub mod uefi_file_installer;
pub mod webaccess;
pub mod web_fetch;
pub mod web_storage;
pub mod dom_runtime;
pub mod browser_forms;
pub mod browser_downloads;
pub mod browser_upload;
pub mod media;
pub mod hda_audio;
pub mod screenshot;
pub mod image_viewer;
pub mod xc;

pub mod fluent_layout;
pub mod fluent_cursor;
pub mod fluent;

pub mod fluent_input;
pub mod fluent_recycle;

pub mod version;

pub mod tls_verify;
#[cfg(target_os="none")]
mod tls_heap;

pub mod html_entities;

pub mod wallpaper_store;
pub mod connect_four;
pub mod colorfusion;
pub mod picturecompress;
pub mod file_apps;

pub mod paged_edt;
