//! Register the SSD's installed EFI boot files with UEFI firmware.
//!
//! The bare-metal KosmOS kernel cannot safely call UEFI Boot Services after
//! ExitBootServices. Therefore the EFI USB launcher runs this repair on the
//! NEXT USB boot following a successful, marker-finalized INSTALL UEFI.
//!
//! Non-destructive: only creates a new Boot#### variable and updates BootOrder
//! if it can identify the installed SSD by the finalized KOSHD82.TAG file.
//! No block writes, no partition edits, no writes to the USB medium.

use alloc::{format, vec::Vec};
use uefi::boot::{self, LoadImageSource};
use uefi::proto::BootPolicy;
use uefi::proto::device_path::{DevicePath, DeviceType, DeviceSubType, build::{self, DevicePathBuilder}};
use uefi::proto::media::file::{File, FileAttribute, FileMode};
use uefi::proto::media::fs::SimpleFileSystem;
use uefi::runtime::{self, VariableAttributes, VariableVendor};
use uefi::{cstr16, CString16, Status};

const DESCRIPTION: &str = "KosmOS 8 UEFI SSD";
const VARIABLE_GUID: VariableVendor = VariableVendor::GLOBAL_VARIABLE;
const ATTR: VariableAttributes = VariableAttributes::NON_VOLATILE
    .union(VariableAttributes::BOOTSERVICE_ACCESS)
    .union(VariableAttributes::RUNTIME_ACCESS);

fn find_installed_ssd_path() -> Result<Option<Vec<u8>>, Status> {
    let handles = boot::find_handles::<SimpleFileSystem>().map_err(|e| e.status())?;
    let mut match_path: Option<Vec<u8>> = None;
    for handle in handles {
        let identified = (|| {
            let mut fs = boot::open_protocol_exclusive::<SimpleFileSystem>(handle).ok()?;
            let mut root = fs.open_volume().ok()?;
            // USB install media contains KOSUSB82.TAG instead. Only a successfully
            // finalized installed medium contains KOSHD82.TAG with this content.
            let mut tag = root.open(cstr16!("KOSHD82.TAG"), FileMode::Read, FileAttribute::empty())
                .ok()?.into_regular_file()?;
            let mut signature = [0u8; 8];
            if tag.read(&mut signature).ok()? != signature.len() || &signature != b"KOSHD82!" {
                return None;
            }
            // Validate both the EFI entry point and root chainload target exist.
            let mut efi = root.open(cstr16!(r"EFI\BOOT\BOOTX64.EFI"), FileMode::Read,
                FileAttribute::empty()).ok()?.into_regular_file()?;
            let mut loader = root.open(cstr16!("bootloader"), FileMode::Read,
                FileAttribute::empty()).ok()?.into_regular_file()?;
            let mut mz = [0u8; 2];
            if efi.read(&mut mz).ok()? != 2 || &mz != b"MZ" { return None; }
            if loader.read(&mut mz).ok()? != 2 || &mz != b"MZ" { return None; }
            Some(())
        })().is_some();
        if !identified { continue; }

        let physical_path = boot::open_protocol_exclusive::<DevicePath>(handle)
            .map_err(|e| e.status())?;

        // Some old AMI UEFI firmwares cannot resolve the full PCI/SATA device
        // path after reboot. Try the ordinary full path and the UEFI-defined
        // short-form HD(partition) path. Only register a path LoadImage accepts.
        let nodes: Vec<_> = physical_path.node_iter().collect();
        let mut selected: Option<Vec<u8>> = None;
        for short_form in [false, true] {
            let mut vec = Vec::new();
            let mut builder = DevicePathBuilder::with_vec(&mut vec);
            let start = if short_form {
                match nodes.iter().position(|n| {
                    n.full_type() == (DeviceType::MEDIA, DeviceSubType::MEDIA_HARD_DRIVE)
                }) {
                    Some(i) => i,
                    None => continue,
                }
            } else { 0 };
            for node in nodes[start..].iter() {
                builder = builder.push(node).map_err(|_| Status::LOAD_ERROR)?;
            }
            builder = builder.push(&build::media::FilePath {
                path_name: cstr16!(r"\EFI\BOOT\BOOTX64.EFI"),
            }).map_err(|_| Status::LOAD_ERROR)?;
            let path = builder.finalize().map_err(|_| Status::LOAD_ERROR)?;
            if let Ok(loaded) = boot::load_image(
                boot::image_handle(),
                LoadImageSource::FromDevicePath {
                    device_path: path,
                    boot_policy: BootPolicy::ExactMatch,
                },
            ) {
                boot::unload_image(loaded).map_err(|e| e.status())?;
                selected = Some(path.as_bytes().to_vec());
                // Prefer the exact full path verified by LoadImage on this
                // fixed FUTRO SSD; older AMI firmware may not resolve
                // a short-form HD() option after the next reboot.
                break;
            }
        }
        let Some(candidate) = selected else { return Err(Status::NOT_FOUND); };
        if match_path.is_some() { return Err(Status::ACCESS_DENIED); }
        match_path = Some(candidate);
    }
    Ok(match_path)
}

fn variable_name(number: u16) -> Result<CString16, Status> {
    CString16::try_from(format!("Boot{:04X}", number).as_str())
        .map_err(|_| Status::INVALID_PARAMETER)
}

fn make_load_option(path: &[u8]) -> Result<Vec<u8>, Status> {
    if path.len() > u16::MAX as usize || path.len() < 4 { return Err(Status::INVALID_PARAMETER); }
    let mut data = Vec::new();
    data.extend_from_slice(&1u32.to_le_bytes()); // LOAD_OPTION_ACTIVE
    data.extend_from_slice(&(path.len() as u16).to_le_bytes());
    for character in DESCRIPTION.encode_utf16() {
        data.extend_from_slice(&character.to_le_bytes());
    }
    data.extend_from_slice(&0u16.to_le_bytes());
    data.extend_from_slice(path);
    Ok(data)
}

/// Returns true if a Boot#### entry was newly registered or BootOrder repaired.
/// Never prevents the USB kernel from booting if NVRAM is read-only.
pub fn repair_installed_ssd_boot_option() -> Result<bool, Status> {
    let Some(path) = find_installed_ssd_path()? else { return Ok(false); };
    let desired = make_load_option(&path)?;
    let mut current_entry = None;
    let mut obsolete_entry = None;
    let mut free_entry = None;
    // A previous v8.0.9 entry may point to an unbootable path. Reuse that
    // specifically named entry rather than leaving a dead first boot option.
    let description_prefix = &desired[6..];
    let description_bytes = (DESCRIPTION.encode_utf16().count() + 1) * 2;
    let description_prefix = &description_prefix[..description_bytes];

    // Restrict registrations to a fixed range. Never overwrite existing firmware
    // entries and avoid duplicating the same KosmOS entry on repeat USB boots.
    for num in 0xB800u16..=0xB8FFu16 {
        let name = variable_name(num)?;
        match runtime::get_variable_boxed(&name, &VARIABLE_GUID) {
            Ok((contents, _)) => {
                if contents.as_ref() == desired.as_slice() {
                    current_entry = Some(num);
                    break;
                }
                if obsolete_entry.is_none() && contents.len() >= 6 + description_bytes
                    && &contents[6..6 + description_bytes] == description_prefix {
                    obsolete_entry = Some(num);
                }
            }
            Err(err) if err.status() == Status::NOT_FOUND => {
                if free_entry.is_none() {free_entry = Some(num);}
            }
            Err(_) => return Err(Status::DEVICE_ERROR),
        }
    }
    let (slot, needs_write) = match current_entry {
        Some(n) => (n, false),
        None => (obsolete_entry.or(free_entry).ok_or(Status::OUT_OF_RESOURCES)?, true),
    };
    if needs_write {
        let name = variable_name(slot)?;
        runtime::set_variable(&name, &VARIABLE_GUID, ATTR, &desired)
            .map_err(|e| e.status())?;
    }

    let mut order = match runtime::get_variable_boxed(cstr16!("BootOrder"), &VARIABLE_GUID) {
        Ok((data, _)) => data.to_vec(),
        Err(err) if err.status() == Status::NOT_FOUND => Vec::new(),
        Err(err) => return Err(err.status()),
    };
    if order.len() % 2 != 0 || order.len() > 512 { return Err(Status::INVALID_PARAMETER); }
    if order.chunks_exact(2).any(|x| u16::from_le_bytes([x[0],x[1]]) == slot) {
        return Ok(needs_write);
    }
    // Put the newly registered entry FIRST. Removing the USB stick allows
    // firmware to start it on the following reset; the USB stick itself still
    // works as a recovery medium.
    let mut new_order = Vec::with_capacity(order.len()+2);
    new_order.extend_from_slice(&slot.to_le_bytes());
    new_order.append(&mut order);
    runtime::set_variable(cstr16!("BootOrder"), &VARIABLE_GUID, ATTR, &new_order)
        .map_err(|e| e.status())?;
    Ok(true)
}
