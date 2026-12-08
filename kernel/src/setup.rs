// Installer decisions and messages for supported boot environments.
// Setup/Secure UI text belongs here, not in the normal shell.
// README language policy: English.

pub const SECURE_HEADER: &str = "===KOSMOS SECURE===";
pub const SETUP_PASSWORD_PROMPT: &str = "SETUP PW>";
pub const QEMU_IMAGE_COPY_NOT_REQUIRED: &str = "QEMU/Test mode: no real image copy and no forced install reboot; KosmOS prepares the test FS directly.";
pub const VBOX_IMAGE_COPY_REQUIRED: &str = "VirtualBox safe install: KosmOS checks the main disk first, writes image/FS markers if needed, then continues without a hard reboot.";
pub const REAL_DISK_IMAGE_COPY_REQUIRED: &str = "Copying the USB stick image to the main disk now.";
pub const REMOVE_INSTALL_USB_PROMPT: &str = "The OS was copied on the main disk. Please remove the stick now and then press enter to reboot.";
pub const POST_REBOOT_FS_MESSAGE: &str = "KosmOS validates storage and continues setup without an automatic FS reboot.";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstallTargetMode {
    QemuNoCopy,
    VirtualBoxCopyReboot,
    RealDiskCopyReboot,
}

pub fn setup_header() -> &'static str { SECURE_HEADER }
pub fn setup_password_prompt() -> &'static str { SETUP_PASSWORD_PROMPT }
pub fn vm_image_copy_message() -> &'static str { QEMU_IMAGE_COPY_NOT_REQUIRED }

pub fn install_mode_for_hypervisor(kind: crate::cpuhandle::HypervisorKind) -> InstallTargetMode {
    match kind {
        crate::cpuhandle::HypervisorKind::Qemu | crate::cpuhandle::HypervisorKind::Kvm => InstallTargetMode::QemuNoCopy,
        crate::cpuhandle::HypervisorKind::VirtualBox => InstallTargetMode::VirtualBoxCopyReboot,
        _ => InstallTargetMode::RealDiskCopyReboot,
    }
}

pub fn installer_first_message(kind: crate::cpuhandle::HypervisorKind) -> &'static str {
    match install_mode_for_hypervisor(kind) {
        InstallTargetMode::QemuNoCopy => QEMU_IMAGE_COPY_NOT_REQUIRED,
        InstallTargetMode::VirtualBoxCopyReboot => VBOX_IMAGE_COPY_REQUIRED,
        InstallTargetMode::RealDiskCopyReboot => REAL_DISK_IMAGE_COPY_REQUIRED,
    }
}

pub fn installer_post_reboot_message(install_usb_present: bool) -> &'static str {
    if install_usb_present { REMOVE_INSTALL_USB_PROMPT } else { POST_REBOOT_FS_MESSAGE }
}


pub fn installer_image_stage_done() -> bool {
    let mut buf = [0u8; 8];
    crate::storage::read_file("/SYSTEM/setup/image-copied.flag", &mut buf).is_ok()
}

pub fn installer_fs_beside_image_done() -> bool {
    let mut buf = [0u8; 8];
    crate::storage::read_file("/SYSTEM/setup/fs-beside-image.flag", &mut buf).is_ok()
}

pub fn installer_main_disk_image_ready() -> bool {
    // On real hardware, only the raw KOSHD marker proves that the boot image is
    // on the internal disk. Do not touch KosmFS merely to look for old flag files
    // before image-copy has run; that previously triggered premature disk I/O.
    if matches!(crate::cpuhandle::hypervisor_kind(), crate::cpuhandle::HypervisorKind::None) {
        return crate::storage::bios_main_disk_image_ready();
    }
    crate::storage::bios_main_disk_image_ready()
        || (installer_image_stage_done() && installer_fs_beside_image_done())
}

pub fn installer_should_prepare_image_stage(kind: crate::cpuhandle::HypervisorKind) -> bool {
    match kind {
        crate::cpuhandle::HypervisorKind::Qemu | crate::cpuhandle::HypervisorKind::Kvm => false,
        _ => !installer_main_disk_image_ready(),
    }
}

pub fn installer_should_reboot_immediately_after_image_copy(kind: crate::cpuhandle::HypervisorKind) -> bool {
    // Reboot physical machines after the user removes installation media.
    // Virtual machines continue the setup without rebooting.
    !matches!(kind, crate::cpuhandle::HypervisorKind::Qemu | crate::cpuhandle::HypervisorKind::Kvm | crate::cpuhandle::HypervisorKind::VirtualBox)
}

pub fn installer_virtualbox_soft_resume_message() -> &'static str {
    "VirtualBox: image/FS markers are now on the main disk. Continuing without hard reboot to avoid a blank screen."
}

pub fn installer_image_already_on_main_disk_message() -> &'static str {
    "Image already found on the main disk; skipping image copy and continuing setup."
}

pub fn installer_single_disk_message() -> &'static str {
    "Single-disk install path: no second installer disk found, so KosmOS initializes this disk directly and continues setup."
}


/// Execute the disk-image copy hook for VirtualBox and real-disk installs.
///
/// Real hardware uses the native USB Mass Storage -> AHCI block-copy backend.
/// VirtualBox keeps its non-destructive marker path because its emulated disk
/// layout is used only for development and should not be raw-cloned in-guest.
pub fn copy_installer_image_to_target_disk() -> Result<(), crate::storage::FsError> {
    // Continue the installation without an unnecessary reset.
    // VirtualBox can enter a black-screen / invalid saved-state path after a hard
    // install reboot. In VBox we therefore never do a destructive raw-image copy
    // inside the guest. We prepare the writable KosmFS control area and write the
    // same image-ready markers, so the next setup pass can detect that the main
    // disk is already prepared and continue instead of copying/rebooting again.
    if matches!(crate::cpuhandle::hypervisor_kind(), crate::cpuhandle::HypervisorKind::VirtualBox) {
        crate::console::write_fmt(format_args!("VirtualBox: checking main disk image markers...
"));
        if installer_main_disk_image_ready() {
            crate::console::write_fmt(format_args!("VirtualBox: image already present on main disk.
"));
            return Ok(());
        }
        crate::console::write_fmt(format_args!("VirtualBox: preparing safe main-disk image state...
"));
        let _ = crate::storage::format_empty_filesystem();
        let _ = crate::storage::mkdir("/SYSTEM");
        let _ = crate::storage::mkdir("/SYSTEM/setup");
        crate::storage::write_file(
            "/SYSTEM/setup/image-copied.flag",
            b"VirtualBox safe image stage completed; hard reboot intentionally skipped.
",
        )?;
        let _ = crate::storage::write_file(
            "/SYSTEM/setup/fs-beside-image.flag",
            b"KosmFS control area is ready on the VirtualBox main disk.
",
        );
        return Ok(());
    }

    // Real hardware path: shell::init already tried the destructive raw copy as
    // the first boot action. If the thin client exposes only one BIOS/ATA disk,
    // do not break setup by trying again here; keep running from stick/RAM.
    match crate::storage::copy_installer_stick_to_main_disk_first_with_progress() {
        Ok(_) => Ok(()),
        Err(crate::storage::FsError::NoDisk) => {
            crate::console::write_fmt(format_args!("Image copy still not possible here; continuing without disk copy.
"));
            Ok(())
        }
        Err(e) => Err(e),
    }
}

pub fn installer_copy_then_reboot_message() -> &'static str {
    REMOVE_INSTALL_USB_PROMPT
}


/// Short visible countdown delay before the required post-image-copy reboot.
/// This deliberately uses a simple CPU delay so it works before normal drivers are ready.
pub fn installer_reboot_delay_5s() {
    let mut remaining: u64 = 5;
    while remaining > 0 {
        crate::console::write_fmt(format_args!("Reboot in {}...\n", remaining));
        let mut inner: u64 = 0;
        while inner < 20_000_000 {
            unsafe { core::arch::asm!("pause", options(nomem, nostack, preserves_flags)); }
            inner += 1;
        }
        remaining -= 1;
    }
}
