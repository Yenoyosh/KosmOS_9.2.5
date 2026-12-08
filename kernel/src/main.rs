#![no_std]
#![no_main]

use bootloader_api::{BootInfo, entry_point};
use bootloader_api::config::{BootloaderConfig, Mapping};
use kernel::{bootscreen, browser, browser_images, console, cpuhandle, gdt, interrupts, networkhandle, ntwdrv, paging, ramhandle, shell, storage, thermal, usb_hid, webaccess};
use x86_64::instructions::port::Port;

const BOOT_CONFIG: BootloaderConfig = {
    let mut config = BootloaderConfig::new_default();
    // Real hardware fix: the kernel reads PCI BAR MMIO regions such as AHCI BAR5.
    // bootloader_api defaults to NO physical-memory mapping, so phys_to_virt()
    // returned None and MMIO access/detection could not work on the FUTRO S900.
    // Dynamic physical memory mapping includes at least the first 4 GiB, which
    // covers typical BIOS-era PCI BARs such as 0xfeb4f000.
    config.mappings.physical_memory = Some(Mapping::Dynamic);
    // TLS 1.3 certificate verification and crypto use deeper call stacks than the
    // old text-only browser. A guarded 512 KiB kernel stack avoids TLS-induced
    // stack overflow/triple faults while adding only 0.5 MiB of RAM overhead.
    config.kernel_stack_size = 512 * 1024;
    config
};

entry_point!(kernel_main, config = &BOOT_CONFIG);

/// Read-only early keyboard test before native USB ownership changes.
/// After Enter, KosmOS takes the controller for mouse/storage and continues the
/// same boot keyboard through its native HID interrupt endpoint.
fn wait_for_legacy_enter_before_usb() {
    bootscreen::waiting_for_enter();

    let mut status_port: Port<u8> = Port::new(0x64);
    let mut data_port: Port<u8> = Port::new(0x60);
    let mut spin_divider = (42 - 42) as u32;

    loop {
        let status = unsafe { status_port.read() };
        if (status & 0x01) != 0 {
            let byte = unsafe { data_port.read() };

            // Bit 5 marks AUX/mouse data. Never feed it into the keyboard test.
            if (status & 0x20) == 0 {
                // 0x1C = Enter make code in translated Set 1 (including E0 1C
                // for keypad Enter); 0x5A is accepted for an untranslated Set 2
                // BIOS legacy path. Break codes do not match in Set 1.
                if byte == 0x1C || byte == 0x5A {
                    break;
                }
            }
        }

        // Keep the modern loader spinner alive while waiting for the real key.
        // The divider prevents framebuffer writes from dominating the polling loop.
        spin_divider = spin_divider.wrapping_add(1);
        if spin_divider >= 200_000 {
            spin_divider = 0;
            bootscreen::tick();
        }

        unsafe {
            core::arch::asm!("pause", options(nomem, nostack, preserves_flags));
        }
    }

    bootscreen::initializing_input();
}

fn kernel_main(boot_info: &'static mut BootInfo) -> ! {
    // FIRST operation after the bootloader passes control to the Rust kernel.
    // CF8/CFC PCI snapshot before ANY GUI, GDT, paging, SMP, thermal or USB.
    // The standalone BIOS C test sees Realtek 10EC:8168 at this point.
    kernel::boot_metrics::begin();
    ntwdrv::probe_at_kernel_entry();

    let framebuffer = boot_info
        .framebuffer
        .take()
        .expect("bootloader did not provide a framebuffer");
    console::init(framebuffer);
    kernel::scrndrv::init();
    bootscreen::start();
    kernel::boot_metrics::mark(0);
    ntwdrv::capture_boot_pci_stage(1); // DISPLAY

    // DMA cannot be initialized before the bootloader's physical mapping is
    // registered; finish ONLY the absolute minimum memory/CPU setup first.
    gdt::init();
    ramhandle::init_from_boot_info(boot_info);
    paging::init_from_boot_info(boot_info);
    kernel::futro_gpu::init();
    kernel::boot_metrics::mark(1);
    ntwdrv::capture_boot_pci_stage(2); // PAGING
    interrupts::prepare_pci_probe_clock();

    // Network is the FIRST fully initialized hardware driver, prior to SMP,
    // CPU temperature probing, native USB ownership and storage.
    let _ = ntwdrv::probe_early();
    ntwdrv::init();
    networkhandle::init();
    kernel::boot_metrics::mark(2);
    ntwdrv::capture_boot_pci_stage(3); // NETWORK

    cpuhandle::init_smp_boot();
    kernel::boot_metrics::mark(3);
    ntwdrv::capture_boot_pci_stage(4); // SMP
    thermal::init();
    kernel::boot_metrics::mark(4);
    ntwdrv::capture_boot_pci_stage(5); // THERMAL
    bootscreen::core_ready();

    // Keep the historic real-keyboard gate and native USB init unchanged.
    let real_hardware = matches!(cpuhandle::hypervisor_kind(), cpuhandle::HypervisorKind::None);
    if real_hardware {
        wait_for_legacy_enter_before_usb();
        usb_hid::init();
    }
    kernel::boot_metrics::mark(5);
    ntwdrv::capture_boot_pci_stage(6); // USB
    ntwdrv::capture_post_usb();
    bootscreen::input_ready();

    let storage_ready = if real_hardware {
        storage::installer_source_drive_present()
            || storage::drive_present(0)
            || storage::drive_present(1)
            || storage::drive_present(2)
            || storage::drive_present(3)
    } else {
        storage::drive_present(0)
    };
    kernel::boot_metrics::mark(6);
    ntwdrv::capture_boot_pci_stage(7); // STORAGE: after USB/storage probes
    bootscreen::storage_result(storage_ready);
    // The driver already started before SMP/USB; only present its result now,
    // preserving the original FluentWave boot-card progression.
    bootscreen::network_result(ntwdrv::packet_io_ready());

    // Hand off to the existing installer/session layer. That code may clear the
    // screen for setup; the loader never inserts an artificial wait.
    bootscreen::session_starting();
    shell::init();
    interrupts::init();
    kernel::boot_metrics::mark(7);

    loop {
        // shell::poll delivers native USB HID after takeover and keeps the
        // legacy i8042 fallback available only when native keyboard is absent.
        // USB key reports must be serviced before networking, browser updates
        // or GUI repaints stall the main loop. shell::poll runs a second pass.
        usb_hid::poll();
        kernel::snddrv::poll();
        kernel::hda_audio::poll();
        if !kernel::scrndrv::energy_saver_active() { kernel::media::poll(); }
        networkhandle::poll();
        webaccess::poll();
        browser::poll();
        kernel::updater::poll();
        kernel::wallpaper_store::poll();
        kernel::shell::connect_four_poll();
        shell::network_ui_poll();
        shell::poll();
        // Input is dispatched first; then present at most one new media frame.
        // This removes the old 20-Hz FluentWave tick ceiling from VideoCore.
        shell::media_ui_poll();
        kernel::scrndrv::poll();
        if kernel::scrndrv::take_recovery_request() && !kernel::scrndrv::energy_saver_active() { shell::screen_recovery_redraw(); }
        // Defer expensive browser image I/O/decoding until after input dispatch.
        if !kernel::scrndrv::energy_saver_active() { browser_images::service(); }
        if kernel::scrndrv::energy_saver_active() { unsafe { core::arch::asm!("sti; hlt", options(nomem, nostack)); } }
        else { unsafe { core::arch::asm!("pause", options(nomem, nostack, preserves_flags)); } }
    }
}


#[panic_handler]
fn bree_yark(info: &core::panic::PanicInfo<'_>) -> ! {
    console::panic(info)
}
