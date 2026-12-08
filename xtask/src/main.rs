#[path = "../../kernel/src/version.rs"]
mod version;

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write, Seek};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

use anyhow::{Context, Result, bail};
use bootloader::{BiosBoot, BootConfig, UefiBoot};
use fatfs::{FileSystem, FormatVolumeOptions, FsOptions};

fn main() -> Result<()> {
    // Resolve the workspace at runtime rather than baking in the directory from
    // the machine that compiled xtask. Important when target/ is reused between
    // KosmOS releases or copied alongside a newer checkout.
    let root = workspace_root()?;
    check_build_identity(&root)?;
    println!("xtask source workspace: {}", root.display());
    println!("xtask release identity: {} (0x{:08X}) - {}", version::TEXT, version::IMAGE_TAG, version::BUILD_LABEL);

    let mut args = env::args().skip(1);
    let Some(command) = args.next() else {
        print_usage();
        return Ok(());
    };

    match command.as_str() {
        "build-image" => {
            let release = args.any(|arg| arg == "--release");
            let image = build_image(release)?;
            println!("BIOS image created at {}", image.display());
        }
        "build-uefi-image" => {
            let release = args.any(|arg| arg == "--release");
            let image = build_uefi_image(release)?;
            println!("UEFI image created at {}", image.display());
        }
        "build-uefi-iso" => {
            let release = args.any(|arg| arg == "--release");
            let iso = build_uefi_iso(release)?;
            println!("UEFI ISO created at {}", iso.display());
        }
        "build-usb-uefi-image" => {
            let release = args.any(|arg| arg == "--release");
            let image = build_usb_uefi_image(release)?;
            println!("Hardware USB UEFI image created at {}", image.display());
        }
        "build-usb-bios-image" => {
            let release = args.any(|arg| arg == "--release");
            let image = build_usb_bios_image(release)?;
            println!("Hardware USB BIOS image created at {}", image.display());
        }
        "build-usb-bios-noapi-image" => {
            let release = args.any(|arg| arg == "--release");
            let image = build_usb_bios_noapi_image(release)?;
            println!("Experimental no-api USB BIOS image created at {}", image.display());
        }
        "build-bios-iso" => {
            let release = args.any(|arg| arg == "--release");
            let iso = build_bios_iso(release)?;
            println!("BIOS ISO created at {}", iso.display());
        }
        "build-all-custom" => {
            let release = args.any(|arg| arg == "--release");
            let built = build_all_custom(release)?;
            println!("\nKosmOS v8 all-in-one build finished:");
            for path in built {
                println!("  {}", path.display());
            }
        }
        "run-qemu" => {
            // KosmOS v7: cargo run-qemu should show the custom UEFI bootloader.
            // Keep the old BIOS runner available through runbiosimgwithcustombootloader.bat.
            let release = args.any(|arg| arg == "--release");
            let iso = build_uefi_iso(release)?;
            run_qemu_uefi_iso(&iso)?;
        }
        "run-qemu-uefi" => {
            let release = args.any(|arg| arg == "--release");
            let image = build_uefi_image(release)?;
            run_qemu_uefi(&image)?;
        }
        _ => {
            print_usage();
            bail!("unknown xtask command: {command}");
        }
    }

    Ok(())
}

fn print_usage() {
    eprintln!("Usage:");
    eprintln!("  cargo xtask build-image [--release]");
    eprintln!("  cargo xtask build-uefi-image [--release]");
    eprintln!("  cargo xtask build-uefi-iso [--release]");
    eprintln!("  cargo xtask build-usb-uefi-image [--release]");
    eprintln!("  cargo xtask build-usb-bios-image [--release]");
    eprintln!("  cargo xtask build-usb-bios-noapi-image [--release]");
    eprintln!("  cargo xtask build-bios-iso [--release]");
    eprintln!("  cargo xtask build-all-custom [--release]");
    eprintln!("  cargo xtask run-qemu [--release]");
    eprintln!("  cargo xtask run-qemu-uefi [--release]");
}

fn build_image(release: bool) -> Result<PathBuf> {
    let workspace_root = workspace_root()?;
    let profile = if release { "release" } else { "debug" };

    run_checked(
        Command::new("cargo")
            .arg("build")
            .arg("--package")
            .arg("kernel")
            .arg("--target")
            .arg("x86_64-unknown-none")
            .args(release.then_some("--release"))
            .current_dir(&workspace_root),
        "failed to build kernel",
    )?;

    let kernel_binary = workspace_root
        .join("target")
        .join("x86_64-unknown-none")
        .join(profile)
        .join(kernel_binary_name());
    let image_path = workspace_root
        .join("target")
        .join(profile)
        .join("kosmosv9-bios.img");
    let data_path = workspace_root
        .join("target")
        .join(profile)
        .join("kosmos-data.img");

    let mut boot_config = BootConfig::default();
    boot_config.frame_buffer.minimum_framebuffer_width = Some(800);
    boot_config.frame_buffer.minimum_framebuffer_height = Some(600);
    boot_config.frame_buffer_logging = false;

    // ELF trailing zero padding does not add loadable segments. Stable on-disk
    // FAT kernel length is required by the existing bootloader_api redirect.
    const FILEBOOT_SLOT_BYTES:u64=10*1024*1024;
    let actual=fs::metadata(&kernel_binary)?.len();
    if actual>FILEBOOT_SLOT_BYTES{bail!("kernel ELF {} exceeds fixed FileBoot slot {}: build a new USB layout",actual,FILEBOOT_SLOT_BYTES);}
    let padded=workspace_root.join("target").join(profile).join("fileboot-kernel.elf");
    fs::copy(&kernel_binary,&padded)?;OpenOptions::new().write(true).open(&padded)?.set_len(FILEBOOT_SLOT_BYTES)?;
    println!("Actual kernel ELF: {} bytes; fixed FileBoot slot: {} bytes",actual,FILEBOOT_SLOT_BYTES);
    let mut builder = BiosBoot::new(&padded);
    builder.set_boot_config(&boot_config);
    builder
        .create_disk_image(&image_path)
        .with_context(|| format!("failed to create BIOS image at {}", image_path.display()))?;

    let original_boot_lba = install_custom_nasm_bootloader(&workspace_root, &image_path, profile)
        .with_context(|| "failed to install KosmOS v9.2.5 custom NASM BIOS bootloader")?;

    append_system64_bundle(&workspace_root, &image_path, &padded, profile, original_boot_lba)
        .with_context(|| "failed to append /SYSTEM/64 boot metadata")?;

    ensure_data_image(&data_path)?;

    Ok(image_path)
}


const SECTOR_SIZE: usize = 512;

fn install_custom_nasm_bootloader(workspace_root: &Path, image_path: &Path, profile: &str) -> Result<u32> {
    let nasm = find_nasm();
    let boot_dir = workspace_root.join("boot");
    let stage1_asm = boot_dir.join("bootloader.asm");
    let stage2_asm = boot_dir.join("stage2.asm");
    let out_dir = workspace_root.join("target").join(profile);
    let stage1_out = out_dir.join("kosmosv9-stage1.bin");
    let stage2_out = out_dir.join("kosmosv9-stage2.bin");

    if !stage1_asm.exists() {
        bail!("stage1 ASM missing at {}", stage1_asm.display());
    }
    if !stage2_asm.exists() {
        bail!("stage2 ASM missing at {}", stage2_asm.display());
    }

    let original_sector0 = read_exact_sector0(image_path)?;
    let mut image_size = fs::metadata(image_path)
        .with_context(|| format!("failed to stat {}", image_path.display()))?
        .len();
    if image_size % SECTOR_SIZE as u64 != 0 {
        let pad = SECTOR_SIZE as u64 - (image_size % SECTOR_SIZE as u64);
        let mut f = OpenOptions::new().append(true).open(image_path)
            .with_context(|| format!("failed to pad {}", image_path.display()))?;
        f.write_all(&vec![0; pad as usize])?;
        image_size += pad;
    }

    let stage2_lba = image_size / SECTOR_SIZE as u64;

    compile_nasm(&nasm, &[
        "-f".into(), "bin".into(),
        format!("-DORIGINAL_BOOT_LBA={}", stage2_lba + 1),
        format!("-DFILEBOOT_TAG=0x{:08X}", version::IMAGE_TAG),
        stage2_asm.display().to_string(),
        "-o".into(), stage2_out.display().to_string(),
    ])?;
    let first_stage2 = pad_file_to_sector(&stage2_out)?;
    let mut stage2_sectors = (first_stage2.len() + SECTOR_SIZE - 1) / SECTOR_SIZE;
    let original_boot_lba = stage2_lba + stage2_sectors as u64;

    compile_nasm(&nasm, &[
        "-f".into(), "bin".into(),
        format!("-DORIGINAL_BOOT_LBA={}", original_boot_lba),
        format!("-DFILEBOOT_TAG=0x{:08X}", version::IMAGE_TAG),
        stage2_asm.display().to_string(),
        "-o".into(), stage2_out.display().to_string(),
    ])?;
    let stage2 = pad_file_to_sector(&stage2_out)?;
    stage2_sectors = (stage2.len() + SECTOR_SIZE - 1) / SECTOR_SIZE;

    compile_nasm(&nasm, &[
        "-f".into(), "bin".into(),
        format!("-DSTAGE2_LBA={}", stage2_lba),
        format!("-DSTAGE2_SECTORS={}", stage2_sectors),
        stage1_asm.display().to_string(),
        "-o".into(), stage1_out.display().to_string(),
    ])?;
    let stage1 = fs::read(&stage1_out)
        .with_context(|| format!("failed to read {}", stage1_out.display()))?;
    if stage1.len() != SECTOR_SIZE || &stage1[510..512] != b"\x55\xAA" {
        bail!("compiled stage1 is not a valid 512-byte boot sector");
    }

    let backup_path = image_path.with_extension("img.before-kosmos-custom-bootloader");
    let _ = fs::copy(image_path, &backup_path);

    let mut f = OpenOptions::new().read(true).write(true).open(image_path)
        .with_context(|| format!("failed to open {} for patching", image_path.display()))?;
    f.seek(std::io::SeekFrom::End(0))?;
    f.write_all(&stage2)?;
    f.write_all(&original_sector0)?;
    f.seek(std::io::SeekFrom::Start(0))?;
    f.write_all(&stage1)?;
    f.flush()?;
    drop(f);

    let verify = read_exact_sector0(image_path)?;
    if verify != stage1 {
        bail!("verification failed: sector 0 does not equal custom stage1");
    }

    println!("KosmOS v9.2.5 custom NASM BIOS bootloader installed and verified.");
    println!("  BIOS image: {}", image_path.display());
    println!("  Stage 1:    {}", stage1_out.display());
    println!("  Stage 2:    {}", stage2_out.display());
    println!("  Stage2 LBA: {}", stage2_lba);
    println!("  Sectors:    {}", stage2_sectors);
    Ok(original_boot_lba as u32)
}


fn byte_sum32(data: &[u8]) -> u32 {
    data.iter().fold(0u32, |a, &b| a.wrapping_add(b as u32))
}

/// Describe the existing bootloader FAT copy of the kernel and append only the
/// small SYSTEM/64 metadata plus ich.bin. The ELF itself is NOT appended:
/// rust-osdev bootloader 0.11 already stores the exact kernel ELF as kernel-x86_64
/// in its FAT boot partition. The running kernel follows that FAT chain and mirrors
/// those bytes into KosmFS /SYSTEM/64/hoch.elf after install/update.
#[derive(Clone, Copy)]
struct FatKernelMeta {
    fat_start: u32,
    data_start: u32,
    sectors_per_fat: u32,
    sectors_per_cluster: u8,
    fat_type: u8,
    first_cluster: u32,
    clusters: u32,
}

fn le16_at(b: &[u8], at: usize) -> u16 { u16::from_le_bytes([b[at], b[at+1]]) }
fn le32_at(b: &[u8], at: usize) -> u32 { u32::from_le_bytes([b[at], b[at+1], b[at+2], b[at+3]]) }

fn fat_next_from_image(image: &[u8], meta: FatKernelMeta, cluster: u32) -> Result<Option<u32>> {
    let entry_bytes = if meta.fat_type == 16 { 2u32 } else if meta.fat_type == 32 { 4u32 } else { bail!("unsupported FAT type {}", meta.fat_type) };
    let idx = cluster.checked_mul(entry_bytes).context("FAT index overflow")?;
    if idx / SECTOR_SIZE as u32 >= meta.sectors_per_fat { bail!("FAT cluster outside table"); }
    let pos = (meta.fat_start as usize)
        .checked_mul(SECTOR_SIZE).and_then(|x| x.checked_add(idx as usize))
        .context("FAT byte offset overflow")?;
    let next = if meta.fat_type == 16 {
        let v = u16::from_le_bytes([*image.get(pos).context("FAT16 read")?, *image.get(pos+1).context("FAT16 read")?]) as u32;
        if v >= 0xfff8 { return Ok(None); }
        v
    } else {
        let v = u32::from_le_bytes([
            *image.get(pos).context("FAT32 read")?, *image.get(pos+1).context("FAT32 read")?,
            *image.get(pos+2).context("FAT32 read")?, *image.get(pos+3).context("FAT32 read")?
        ]) & 0x0fff_ffff;
        if v >= 0x0fff_fff8 { return Ok(None); }
        v
    };
    if next < 2 || next >= meta.clusters + 2 { bail!("invalid FAT next cluster {}", next); }
    Ok(Some(next))
}

fn read_kernel_chain_from_image(image: &[u8], meta: FatKernelMeta, kernel_len: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(kernel_len);
    let mut cluster = meta.first_cluster;
    let mut guard = 0u32;
    while out.len() < kernel_len {
        if cluster < 2 || cluster >= meta.clusters + 2 { bail!("kernel FAT cluster out of range"); }
        let first_lba = meta.data_start
            .checked_add((cluster - 2).checked_mul(meta.sectors_per_cluster as u32).context("cluster LBA overflow")?)
            .context("cluster LBA overflow")?;
        for sec in 0..meta.sectors_per_cluster as u32 {
            if out.len() >= kernel_len { break; }
            let pos = (first_lba + sec) as usize * SECTOR_SIZE;
            let end = pos.checked_add(SECTOR_SIZE).context("kernel sector overflow")?;
            let sector = image.get(pos..end).context("kernel sector outside BIOS image")?;
            let take = (kernel_len - out.len()).min(SECTOR_SIZE);
            out.extend_from_slice(&sector[..take]);
        }
        if out.len() >= kernel_len { break; }
        cluster = fat_next_from_image(image, meta, cluster)?.context("kernel FAT chain ended early")?;
        guard += 1;
        if guard > meta.clusters { bail!("kernel FAT chain loop"); }
    }
    Ok(out)
}

fn locate_existing_kernel_in_boot_fat(image_path: &Path, original_boot_lba: u32, kernel: &[u8]) -> Result<FatKernelMeta> {
    if kernel.len() < 4096 { bail!("kernel ELF is too small"); }
    let image = fs::read(image_path).with_context(|| format!("failed to inspect {}", image_path.display()))?;
    let mbr_at = original_boot_lba as usize * SECTOR_SIZE;
    let mbr = image.get(mbr_at..mbr_at + SECTOR_SIZE).context("saved original bootloader MBR outside image")?;
    if &mbr[510..512] != b"\x55\xAA" { bail!("saved original bootloader MBR has no signature"); }

    let mut part = None;
    for idx in 0..4usize {
        let off = 446 + idx * 16;
        let ty = mbr[off + 4];
        let start = le32_at(mbr, off + 8);
        let len = le32_at(mbr, off + 12);
        if (ty == 0x0b || ty == 0x0c || ty == 0x0e || ty == 0x06) && start > 0 && len > 0 {
            part = Some((start, len));
            break;
        }
    }
    let (part_start, part_sectors) = part.context("bootloader FAT partition missing from saved MBR")?;
    let bs_at = part_start as usize * SECTOR_SIZE;
    let bs = image.get(bs_at..bs_at + SECTOR_SIZE).context("bootloader FAT boot sector outside image")?;
    if le16_at(bs, 11) != 512 || bs[510] != 0x55 || bs[511] != 0xaa { bail!("invalid bootloader FAT BPB"); }
    let spc = bs[13] as u32;
    let reserved = le16_at(bs, 14) as u32;
    let fats = bs[16] as u32;
    let root_entries = le16_at(bs, 17) as u32;
    let total = { let v = le16_at(bs, 19) as u32; if v != 0 { v } else { le32_at(bs, 32) } };
    let spf16 = le16_at(bs, 22) as u32;
    let spf = if spf16 != 0 { spf16 } else { le32_at(bs, 36) };
    if spc == 0 || !spc.is_power_of_two() || reserved == 0 || fats == 0 || spf == 0 || total == 0 || total > part_sectors { bail!("unsupported bootloader FAT geometry"); }
    let root_dir_sectors = ((root_entries * 32) + (SECTOR_SIZE as u32 - 1)) / SECTOR_SIZE as u32;
    let fat_start = part_start + reserved;
    let data_relative = reserved + fats * spf + root_dir_sectors;
    if data_relative >= total { bail!("invalid bootloader FAT data start"); }
    let data_start = part_start + data_relative;
    let clusters = (total - data_relative) / spc;
    let fat_type = if clusters < 4085 { 12 } else if clusters < 65525 { 16 } else { 32 };
    if fat_type == 12 { bail!("unexpected FAT12 bootloader partition"); }

    // Find the already-present ELF header at a cluster boundary, then verify the
    // complete FAT chain byte-for-byte against the just-built kernel ELF.
    let prefix_len = kernel.len().min(64);
    let mut found = None;
    for cluster in 2..clusters + 2 {
        let lba = data_start + (cluster - 2) * spc;
        let pos = lba as usize * SECTOR_SIZE;
        if let Some(candidate) = image.get(pos..pos + prefix_len) {
            if candidate == &kernel[..prefix_len] { found = Some(cluster); break; }
        }
    }
    let first_cluster = found.context("could not locate existing kernel-x86_64 ELF in bootloader FAT")?;
    let meta = FatKernelMeta {
        fat_start, data_start, sectors_per_fat: spf, sectors_per_cluster: spc as u8,
        fat_type, first_cluster, clusters,
    };
    let recovered = read_kernel_chain_from_image(&image, meta, kernel.len())?;
    if recovered != kernel { bail!("bootloader FAT kernel does not match built kernel ELF"); }
    Ok(meta)
}

fn append_system64_bundle(workspace_root: &Path, image_path: &Path, kernel_binary: &Path, profile: &str, original_boot_lba: u32) -> Result<()> {
    let kernel = fs::read(kernel_binary)
        .with_context(|| format!("failed to read kernel ELF {}", kernel_binary.display()))?;
    if kernel.len() < 4096 { bail!("invalid SYSTEM/64 kernel input"); }
    let fat = locate_existing_kernel_in_boot_fat(image_path, original_boot_lba, &kernel)?;

    // FileBoot redirect requires the bootloader FAT kernel data clusters to be
    // physically contiguous. Fresh rust-osdev boot images satisfy this; verify
    // it explicitly so an unexpected layout can never produce a misleading
    // successful FileBoot message.
    let image_for_chain = fs::read(image_path)?;
    let cluster_bytes = fat.sectors_per_cluster as usize * SECTOR_SIZE;
    let needed_clusters = (kernel.len() + cluster_bytes - 1) / cluster_bytes;
    let mut cluster = fat.first_cluster;
    for _ in 1..needed_clusters {
        let next = fat_next_from_image(&image_for_chain, fat, cluster)?
            .context("kernel FAT chain ended before contiguous FileBoot mapping")?;
        if next != cluster + 1 { bail!("bootloader FAT kernel is fragmented; refusing unsafe FileBoot redirect"); }
        cluster = next;
    }
    let fat_kernel_lba = fat.data_start
        .checked_add((fat.first_cluster - 2).checked_mul(fat.sectors_per_cluster as u32).context("kernel FAT LBA overflow")?)
        .context("kernel FAT LBA overflow")?;
    let kernel_sectors = (kernel.len() + SECTOR_SIZE - 1) / SECTOR_SIZE;

    let nasm = find_nasm();
    let loader_asm = workspace_root.join("boot").join("fileboot_loader.asm");
    let bootloader_path = workspace_root.join("target").join(profile).join("kosmosv9-fileboot-loader.bin");
    if !loader_asm.exists() { bail!("FileBoot loader ASM missing at {}", loader_asm.display()); }
    compile_nasm(&nasm, &[
        "-f".into(), "bin".into(),
        format!("-DORIGINAL_BOOT_LBA={}", original_boot_lba),
        format!("-DFAT_KERNEL_LBA={}", fat_kernel_lba),
        format!("-DKERNEL_SECTORS={}", kernel_sectors),
        format!("-DKERNEL_LEN={}", kernel.len()),
        format!("-DKERNEL_SUM={}", byte_sum32(&kernel)),
        format!("-DFILEBOOT_TAG=0x{:08X}", version::IMAGE_TAG),
        loader_asm.display().to_string(),
        "-o".into(), bootloader_path.display().to_string(),
    ])?;
    let bootloader = fs::read(&bootloader_path)
        .with_context(|| format!("failed to read {}", bootloader_path.display()))?;
    if bootloader.is_empty() || bootloader.len() > 65024 { bail!("invalid SYSTEM/64 ich.bin size {}", bootloader.len()); }

    let mut f = OpenOptions::new().read(true).write(true).open(image_path)?;
    let mut len = f.metadata()?.len();
    if len % SECTOR_SIZE as u64 != 0 {
        let pad = (SECTOR_SIZE as u64 - (len % SECTOR_SIZE as u64)) as usize;
        f.seek(std::io::SeekFrom::End(0))?; f.write_all(&vec![0u8; pad])?; len += pad as u64;
    }
    let boot_lba = (len / SECTOR_SIZE as u64) as u32;
    f.seek(std::io::SeekFrom::End(0))?;
    f.write_all(&bootloader)?;
    let boot_pad = (SECTOR_SIZE - (bootloader.len() % SECTOR_SIZE)) % SECTOR_SIZE;
    if boot_pad > 0 { f.write_all(&vec![0u8; boot_pad])?; }

    let mut footer = [0u8; SECTOR_SIZE];
    footer[0..8].copy_from_slice(b"K64SYS2\0");
    footer[8..12].copy_from_slice(&version::IMAGE_TAG.to_le_bytes());
    footer[12..16].copy_from_slice(&boot_lba.to_le_bytes());
    footer[16..20].copy_from_slice(&(bootloader.len() as u32).to_le_bytes());
    footer[20..24].copy_from_slice(&fat.first_cluster.to_le_bytes());
    footer[24..28].copy_from_slice(&(kernel.len() as u32).to_le_bytes());
    footer[28..32].copy_from_slice(&byte_sum32(&bootloader).to_le_bytes());
    footer[32..36].copy_from_slice(&byte_sum32(&kernel).to_le_bytes());
    footer[36..44].copy_from_slice(b"SYSTEM64");
    footer[44..48].copy_from_slice(&fat.fat_start.to_le_bytes());
    footer[48..52].copy_from_slice(&fat.data_start.to_le_bytes());
    footer[52..56].copy_from_slice(&fat.sectors_per_fat.to_le_bytes());
    footer[56] = fat.sectors_per_cluster;
    footer[57] = fat.fat_type;
    footer[60..64].copy_from_slice(&fat.clusters.to_le_bytes());
    footer[64..68].copy_from_slice(&original_boot_lba.to_le_bytes());
    f.write_all(&footer)?; f.flush()?;

    // Host-side artifacts stay available for inspection/debugging, but only the
    // bootloader copy is appended to the raw image. hoch.elf remains single-copy.
    let sysdir = workspace_root.join("target").join(profile).join("SYSTEM").join("64");
    fs::create_dir_all(&sysdir)?;
    fs::write(sysdir.join("ich.bin"), &bootloader)?;
    fs::write(sysdir.join("hoch.elf"), &kernel)?;
    println!("SYSTEM/64 FileBoot metadata: ich.bin={} bytes, hoch.elf={} bytes (kernel single-copy in image; BIOS redirect enabled)", bootloader.len(), kernel.len());
    Ok(())
}

fn read_exact_sector0(image_path: &Path) -> Result<Vec<u8>> {
    let mut f = File::open(image_path)
        .with_context(|| format!("failed to open {}", image_path.display()))?;
    let mut sector = vec![0u8; SECTOR_SIZE];
    f.read_exact(&mut sector)
        .with_context(|| format!("failed to read sector 0 from {}", image_path.display()))?;
    if &sector[510..512] != b"\x55\xAA" {
        bail!("sector 0 of {} has no 55 AA boot signature", image_path.display());
    }
    Ok(sector)
}

fn pad_file_to_sector(path: &Path) -> Result<Vec<u8>> {
    let mut data = fs::read(path).with_context(|| format!("failed to read {}", path.display()))?;
    if data.is_empty() {
        bail!("{} is empty", path.display());
    }
    let pad = (SECTOR_SIZE - (data.len() % SECTOR_SIZE)) % SECTOR_SIZE;
    if pad != 0 {
        data.extend(vec![0; pad]);
        fs::write(path, &data).with_context(|| format!("failed to rewrite padded {}", path.display()))?;
    }
    Ok(data)
}

fn compile_nasm(nasm: &Path, args: &[String]) -> Result<()> {
    let status = Command::new(nasm)
        .args(args)
        .status()
        .with_context(|| format!("failed to run NASM at {}", nasm.display()))?;
    if !status.success() {
        bail!("NASM failed with exit status {status}");
    }
    Ok(())
}

fn find_nasm() -> PathBuf {
    if let Ok(path) = env::var("NASM_PATH") {
        return PathBuf::from(path);
    }
    if let Ok(path) = env::var("NASM") {
        return PathBuf::from(path);
    }
    if cfg!(windows) {
        let candidate = PathBuf::from(r"C:\nasm\nasm-3.01-win64\nasm-3.01\nasm.exe");
        if candidate.exists() {
            return candidate;
        }
    }
    PathBuf::from("nasm")
}

fn build_uefi_image(release: bool) -> Result<PathBuf> {
    let workspace_root = workspace_root()?;
    let profile = if release { "release" } else { "debug" };
    let out_dir = workspace_root.join("target").join(profile);
    fs::create_dir_all(&out_dir).with_context(|| format!("failed to create {}", out_dir.display()))?;

    let pxe_dir = out_dir.join("uefi-pxe");
    if pxe_dir.exists() {
        fs::remove_dir_all(&pxe_dir)
            .with_context(|| format!("failed to clean {}", pxe_dir.display()))?;
    }
    fs::create_dir_all(&pxe_dir).with_context(|| format!("failed to create {}", pxe_dir.display()))?;

    create_uefi_tftp_folder(release, &pxe_dir)?;
    let image_path = out_dir.join("kosmosv9-uefi.img");
    create_efi_boot_image(release, &pxe_dir, &image_path)?;
    ensure_data_image(&out_dir.join("kosmos-data.img"))?;
    println!("Custom UEFI FAT image created at {}", image_path.display());
    Ok(image_path)
}

fn build_usb_uefi_image(release: bool) -> Result<PathBuf> {
    let workspace_root = workspace_root()?;
    let profile = if release { "release" } else { "debug" };
    let out_dir = workspace_root.join("target").join(profile);
    fs::create_dir_all(&out_dir).with_context(|| format!("failed to create {}", out_dir.display()))?;

    let pxe_dir = out_dir.join("uefi-usb-pxe");
    if pxe_dir.exists() {
        fs::remove_dir_all(&pxe_dir)
            .with_context(|| format!("failed to clean {}", pxe_dir.display()))?;
    }
    fs::create_dir_all(&pxe_dir).with_context(|| format!("failed to create {}", pxe_dir.display()))?;

    create_uefi_tftp_folder(release, &pxe_dir)?;
    let image_path = out_dir.join("kosmosv9-usb-uefi.img");
    create_efi_usb_hdd_image(release, &pxe_dir, &image_path)?;
    export_uefi_files(release, &workspace_root, &pxe_dir, &out_dir.join("UEFI_USB_FILES"))?;
    // The FAT32 *file-copy* install medium needs a bounded raw boot payload,
    // because the current kernel installer writes verified SSD sectors.
    // INSTALL.K8 is a normal FAT32 file, not the USB's MBR.
    let files_dir = out_dir.join("UEFI_USB_FILES");
    // The file installer only needs the marked MBR and the *used* FAT32
    // partition, not the zero-filled tail of the 64-MiB DD image.
    let mut source_image = File::open(&image_path)?;
    let mut mbr = [0u8; 512];
    source_image.read_exact(&mut mbr)?;
    if &mbr[416..420] != b"K64B" || &mbr[432..440] != b"KOSUSB82" {
        bail!("UEFI install payload missing marker/length");
    }
    let used_sectors = u32::from_le_bytes(mbr[420..424].try_into().unwrap());
    if used_sectors <= 2048 || used_sectors > 131072 {
        bail!("UEFI install payload exceeds 64-MiB system region");
    }
    source_image.seek(std::io::SeekFrom::Start(0))?;
    let payload_bytes = used_sectors as u64 * SECTOR_SIZE as u64;
    let mut destination = File::create(files_dir.join("INSTALL.K8"))?;
    let copied = std::io::copy(&mut source_image.take(payload_bytes), &mut destination)?;
    if copied != payload_bytes { bail!("UEFI install payload truncated"); }
    destination.flush()?;
    let crc=installer_payload_crc32(&image_path)?;
    let index=build_sector_crc_index(&files_dir.join("INSTALL.K8"), used_sectors)?;
    let mut idx_crc=0xffff_ffffu32;
    for &byte in &index {
        idx_crc^=byte as u32;
        for _ in 0..8 {idx_crc=(idx_crc>>1)^if idx_crc&1!=0 {0xEDB8_8320}else{0};}
    }
    let index_crc=!idx_crc;
    fs::write(files_dir.join("BLOCKS.K8"), &index)?;
    fs::write(files_dir.join("KOSUSB82.TAG"), format!("KOSUSB82\nCRC32={crc:08X}\nBLOCKCRC={index_crc:08X}\nFORMAT=UEFI_FILE_INSTALL_V2\n"))?;

    ensure_data_image(&out_dir.join("kosmos-data.img"))?;
    println!("Hardware USB UEFI image created at {}", image_path.display());
    println!("  Flash this file to a USB stick in DD/raw image mode, do not copy it as a file.");
    println!("  Thin client firmware should use UEFI, Secure Boot OFF, USB boot ON.");
    Ok(image_path)
}

// Small per-4-KiB content index. This lets existing UEFI SSD installations
// avoid rereading the unchanged 41-MiB INSTALL.K8 file from slow USB storage.
fn build_sector_crc_index(image: &Path, sectors: u32) -> Result<Vec<u8>> {
    let mut src=File::open(image)?;
    let chunks=(sectors+7)/8;
    let mut out=Vec::with_capacity(20+chunks as usize*4);
    out.extend_from_slice(b"K8BLK001");
    out.extend_from_slice(&sectors.to_le_bytes());
    out.extend_from_slice(&chunks.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // reserved
    let mut sector=0u32;
    let mut buf=[0u8;4096];
    while sector<sectors {
        let blocks=(sectors-sector).min(8);
        src.read_exact(&mut buf[..(blocks*512) as usize])?;
        let mut crc=0xffff_ffffu32;
        for &byte in &buf[..(blocks*512) as usize] {
            crc^=byte as u32;
            for _ in 0..8 {crc=(crc>>1)^if crc&1!=0 {0xEDB8_8320}else{0};}
        }
        out.extend_from_slice(&(!crc).to_le_bytes());
        sector+=blocks;
    }
    Ok(out)
}

// CRC32 over exactly the bounded used boot sectors; the file-copy installer
// independently verifies the same sector range before allowing any SSD writes.
fn installer_payload_crc32(image: &Path) -> Result<u32> {
    let mut input=File::open(image)?;
    let mut mbr=[0u8;512];
    input.read_exact(&mut mbr)?;
    if &mbr[432..440]!=b"KOSUSB82" || &mbr[416..420]!=b"K64B" { bail!("not a valid UEFI installer MBR"); }
    let sectors=u32::from_le_bytes(mbr[420..424].try_into().unwrap());
    if sectors==0 || sectors>131072 {bail!("invalid installer sector count");}
    input.seek(std::io::SeekFrom::Start(0))?;
    let mut remaining=sectors as u64*512;
    let mut crc=0xffff_ffffu32;
    let mut buf=[0u8;8192];
    while remaining>0 {
        let amount=usize::try_from(remaining.min(buf.len() as u64)).unwrap();
        input.read_exact(&mut buf[..amount])?;
        for &byte in &buf[..amount] {
            crc^=byte as u32;
            for _ in 0..8 {crc=(crc>>1)^if crc&1!=0 {0xEDB8_8320}else{0};}
        }
        remaining-=amount as u64;
    }
    Ok(!crc)
}

// Real, directly copyable UEFI folder. All payload files must accompany BOOTX64.EFI.
fn export_uefi_files(release: bool, workspace_root: &Path, pxe_dir: &Path, destination: &Path) -> Result<()> {
    if destination.exists() { fs::remove_dir_all(destination)?; }
    let boot_path = destination.join("EFI").join("BOOT");
    fs::create_dir_all(&boot_path)?;
    let launcher = workspace_root.join("target").join("x86_64-unknown-uefi")
        .join(if release {"release"} else {"debug"}).join("uefi_custom_boot.efi");
    if !launcher.is_file() { bail!("UEFI launcher not built: {}", launcher.display()); }
    fs::copy(&launcher, boot_path.join("BOOTX64.EFI"))?;
    let loader = pxe_dir.join("bootloader");
    if !loader.is_file() { bail!("UEFI kernel loader missing: {}",loader.display()); }
    for entry in fs::read_dir(pxe_dir)? {
        let entry=entry?;
        if entry.file_type()?.is_file() { fs::copy(entry.path(),destination.join(entry.file_name()))?; }
    }
    fs::copy(&loader,boot_path.join("KOSMOSLDR.EFI"))?;
    println!("Direct-copy UEFI files ready: {}",destination.display());
    Ok(())
}

fn build_usb_bios_image(release: bool) -> Result<PathBuf> {
    let workspace_root = workspace_root()?;
    let profile = if release { "release" } else { "debug" };
    let out_dir = workspace_root.join("target").join(profile);
    fs::create_dir_all(&out_dir).with_context(|| format!("failed to create {}", out_dir.display()))?;

    let bios_img = build_image(release)?;
    let usb_img = out_dir.join("kosmosv9-usb-bios.img");
    fs::copy(&bios_img, &usb_img)
        .with_context(|| format!("failed to copy {} to {}", bios_img.display(), usb_img.display()))?;

    let min_usb_size: u64 = 64 * 1024 * 1024;
    {
        let f = OpenOptions::new().read(true).write(true).open(&usb_img)
            .with_context(|| format!("failed to open {}", usb_img.display()))?;
        let len = f.metadata()?.len();
        if len > min_usb_size {
            bail!(
                "{} is {} bytes, larger than the fixed 64 MiB installer copy range; refusing to build a truncated installer",
                usb_img.display(), len
            );
        }
        if len < min_usb_size {
            f.set_len(min_usb_size)
                .with_context(|| format!("failed to pad {}", usb_img.display()))?;
        }
    }
    // v9 build: the boot payload ends at the original (un-padded) BIOS image EOF. The on-disk KOSUSB82/K8 format marker remains unchanged for compatibility.
    // Only these bootable sectors will be installed, never the 64 MiB padding.
    let boot_payload_sectors = ((fs::metadata(&bios_img)?.len() + SECTOR_SIZE as u64 - 1) / SECTOR_SIZE as u64) as u32;
    // Keep the installed boot payload bounded to the established disk layout.
    if boot_payload_sectors > 130_999 {
        bail!("BIOS payload {} sectors exceeds BIOS payload limit (130999 sectors)", boot_payload_sectors);
    }
    patch_bios_usb_mbr_partition(&usb_img, boot_payload_sectors)?;
    let payload_path = out_dir.join("kosmosv9-bootpayload-bios.bin");
    // Export the *patched installer* sectors, not the unmarked BIOS source.
    let source = File::open(&usb_img)?;
    let mut bounded = source.take(boot_payload_sectors as u64 * SECTOR_SIZE as u64);
    let mut output = File::create(&payload_path)?;
    let exported = std::io::copy(&mut bounded, &mut output)?;
    if exported != boot_payload_sectors as u64 * SECTOR_SIZE as u64 {
        bail!("failed to export complete boot payload");
    }
    println!("KosmOS v9 boot payload: {} sectors = {} bytes (not padded 64 MiB)", boot_payload_sectors, boot_payload_sectors as u64 * 512);

    println!("KosmOS v9.2.5 hardware USB BIOS-HDD image created.");
    println!("  Image:      {}", usb_img.display());
    println!("  Layout:     KosmOS MBR boot code + active USB-HDD partition entry");
    println!("  Use this if the thin client falls back to Legacy/BIOS/PXE.");
    println!("  Flash this file to a USB stick in DD/raw image mode, do not copy it as a file.");
    Ok(usb_img)
}


fn build_usb_bios_noapi_image(release: bool) -> Result<PathBuf> {
    let workspace_root = workspace_root()?;
    let profile = if release { "release" } else { "debug" };
    let out_dir = workspace_root.join("target").join(profile);
    fs::create_dir_all(&out_dir).with_context(|| format!("failed to create {}", out_dir.display()))?;

    let nasm = find_nasm();
    let boot_dir = workspace_root.join("boot");
    let stage1_asm = boot_dir.join("bootloader.asm");
    let stage2_asm = boot_dir.join("stage2_noapi.asm");
    let stage3_asm = boot_dir.join("noapi_stage3.asm");
    let stage1_out = out_dir.join("kosmosv9-noapi-stage1.bin");
    let stage2_out = out_dir.join("kosmosv9-noapi-stage2.bin");
    let stage3_out = out_dir.join("kosmosv9-noapi-stage3.bin");
    let image_path = out_dir.join("kosmosv9-usb-bios-noapi.img");

    if !stage1_asm.exists() { bail!("stage1 ASM missing at {}", stage1_asm.display()); }
    if !stage2_asm.exists() { bail!("no-api stage2 ASM missing at {}", stage2_asm.display()); }
    if !stage3_asm.exists() { bail!("no-api stage3 ASM missing at {}", stage3_asm.display()); }

    compile_nasm(&nasm, &[
        "-f".into(), "bin".into(),
        stage3_asm.display().to_string(),
        "-o".into(), stage3_out.display().to_string(),
    ])?;
    let stage3 = pad_file_to_sector(&stage3_out)?;
    let stage3_sectors = (stage3.len() + SECTOR_SIZE - 1) / SECTOR_SIZE;

    // First compile pass: estimate stage2 size with a safe kernel LBA.
    compile_nasm(&nasm, &[
        "-f".into(), "bin".into(),
        "-I".into(), format!("{}{}", workspace_root.display(), std::path::MAIN_SEPARATOR),
        "-DKERNEL_LBA=128".into(),
        format!("-DKERNEL_SECTORS={}", stage3_sectors),
        stage2_asm.display().to_string(),
        "-o".into(), stage2_out.display().to_string(),
    ])?;
    let first_stage2 = pad_file_to_sector(&stage2_out)?;
    let stage2_sectors = (first_stage2.len() + SECTOR_SIZE - 1) / SECTOR_SIZE;
    let stage2_lba: u64 = 1;
    let stage3_lba: u64 = stage2_lba + stage2_sectors as u64;

    // Second pass: compile with the actual stage3 LBA.
    compile_nasm(&nasm, &[
        "-f".into(), "bin".into(),
        "-I".into(), format!("{}{}", workspace_root.display(), std::path::MAIN_SEPARATOR),
        format!("-DKERNEL_LBA={}", stage3_lba),
        format!("-DKERNEL_SECTORS={}", stage3_sectors),
        stage2_asm.display().to_string(),
        "-o".into(), stage2_out.display().to_string(),
    ])?;
    let stage2 = pad_file_to_sector(&stage2_out)?;
    let stage2_sectors = (stage2.len() + SECTOR_SIZE - 1) / SECTOR_SIZE;

    compile_nasm(&nasm, &[
        "-f".into(), "bin".into(),
        format!("-DSTAGE2_LBA={}", stage2_lba),
        format!("-DSTAGE2_SECTORS={}", stage2_sectors),
        stage1_asm.display().to_string(),
        "-o".into(), stage1_out.display().to_string(),
    ])?;
    let stage1 = fs::read(&stage1_out)
        .with_context(|| format!("failed to read {}", stage1_out.display()))?;
    if stage1.len() != SECTOR_SIZE || &stage1[510..512] != b"\x55\xAA" {
        bail!("compiled no-api stage1 is not a valid 512-byte boot sector");
    }

    let min_usb_size: u64 = 64 * 1024 * 1024;
    {
        let mut f = File::create(&image_path)
            .with_context(|| format!("failed to create {}", image_path.display()))?;
        f.set_len(min_usb_size)
            .with_context(|| format!("failed to size {}", image_path.display()))?;
        f.seek(std::io::SeekFrom::Start(0))?;
        f.write_all(&stage1)?;
        f.seek(std::io::SeekFrom::Start(stage2_lba * SECTOR_SIZE as u64))?;
        f.write_all(&stage2)?;
        f.seek(std::io::SeekFrom::Start(stage3_lba * SECTOR_SIZE as u64))?;
        f.write_all(&stage3)?;
        f.flush()?;
    }
    patch_bios_usb_mbr_partition(&image_path, (stage3_lba as u32).saturating_add(stage3_sectors as u32))?;

    println!("KosmOS v7 EXPERIMENTAL no-bootloader-api BIOS image created.");
    println!("  Image:      {}", image_path.display());
    println!("  Layout:     MBR + custom stage1 + stage2 logo + flat stage3 proof");
    println!("  Stage2 LBA: {} sectors: {}", stage2_lba, stage2_sectors);
    println!("  Stage3 LBA: {} sectors: {}", stage3_lba, stage3_sectors);
    println!("  Note:       This proves the BIOS no-api loader path; full BlueGUI still needs a BootInfo-free kernel entry.");
    println!("  Flash this file in Rufus DD/raw mode.");
    Ok(image_path)
}

fn patch_bios_usb_mbr_partition(image_path: &Path, boot_payload_sectors: u32) -> Result<()> {
    const BYTES_PER_SECTOR: u64 = 512;
    let mut f = OpenOptions::new().read(true).write(true).open(image_path)
        .with_context(|| format!("failed to open {}", image_path.display()))?;
    let total_sectors = f.metadata()?.len() / BYTES_PER_SECTOR;
    if total_sectors < 4096 {
        bail!("{} is too small to mark as USB-HDD", image_path.display());
    }

    let mut mbr = [0u8; 512];
    f.seek(std::io::SeekFrom::Start(0))?;
    f.read_exact(&mut mbr)?;
    if &mbr[510..512] != b"\x55\xAA" {
        bail!("{} has no boot signature before USB-HDD patch", image_path.display());
    }

    let start_lba: u32 = 1;
    let sectors = core::cmp::min(total_sectors.saturating_sub(1), u32::MAX as u64) as u32;
    let e = 446usize;
    mbr[e] = 0x80;
    mbr[e + 1] = 0x00;
    mbr[e + 2] = 0x02;
    mbr[e + 3] = 0x00;
    mbr[e + 4] = 0x0C;
    mbr[e + 5] = 0xFE;
    mbr[e + 6] = 0xFF;
    mbr[e + 7] = 0xFF;
    mbr[e + 8..e + 12].copy_from_slice(&start_lba.to_le_bytes());
    mbr[e + 12..e + 16].copy_from_slice(&sectors.to_le_bytes());
    // The v9 installer keeps reading the existing KOSUSB82-compatible explicit length; never copy the 64 MiB padding.
    // The NASM stage1 reserves bytes 416..423 and cannot execute them.
    if &mbr[416..420] != b"K64B" { bail!("stage1 does not reserve K64B metadata at MBR[416..420]"); }
    if boot_payload_sectors == 0 || boot_payload_sectors > 130_999 || boot_payload_sectors as u64 >= total_sectors {
        bail!("invalid boot payload length: {} sectors", boot_payload_sectors);
    }
    mbr[420..424].copy_from_slice(&boot_payload_sectors.to_le_bytes());
    // KosmOS 9.2.5 BIOS: mark this BIOS-HDD image as the installer stick.
    // The kernel installer uses this marker to avoid copying a disk onto itself
    // and to select the other visible disk as the real target disk.
    mbr[432..440].copy_from_slice(b"KOSUSB72");
    let version_code: u32 = version::IMAGE_TAG;
    mbr[440..444].copy_from_slice(&version_code.to_le_bytes());
    mbr[444..446].copy_from_slice(b"K7");
    mbr[510] = 0x55;
    mbr[511] = 0xAA;

    f.seek(std::io::SeekFrom::Start(0))?;
    f.write_all(&mbr)?;
    f.flush()?;
    Ok(())
}

fn build_uefi_iso(release: bool) -> Result<PathBuf> {
    let workspace_root = workspace_root()?;
    let profile = if release { "release" } else { "debug" };
    let out_dir = workspace_root.join("target").join(profile);
    fs::create_dir_all(&out_dir).with_context(|| format!("failed to create {}", out_dir.display()))?;

    let tftp_dir = out_dir.join("uefi-iso-root");
    let efi_boot_img = tftp_dir.join("efiboot.img");
    let iso_path = out_dir.join("kosmosv9-uefi.iso");

    if tftp_dir.exists() {
        fs::remove_dir_all(&tftp_dir)
            .with_context(|| format!("failed to clean {}", tftp_dir.display()))?;
    }
    fs::create_dir_all(&tftp_dir).with_context(|| format!("failed to create {}", tftp_dir.display()))?;

    let pxe_dir = out_dir.join("uefi-pxe");
    if pxe_dir.exists() {
        fs::remove_dir_all(&pxe_dir)
            .with_context(|| format!("failed to clean {}", pxe_dir.display()))?;
    }
    fs::create_dir_all(&pxe_dir).with_context(|| format!("failed to create {}", pxe_dir.display()))?;

    create_uefi_tftp_folder(release, &pxe_dir)?;
    create_efi_boot_image(release, &pxe_dir, &efi_boot_img)?;
    create_iso_from_root(&tftp_dir, &iso_path)?;
    ensure_data_image(&out_dir.join("kosmos-data.img"))?;

    Ok(iso_path)
}

fn build_all_custom(release: bool) -> Result<Vec<PathBuf>> {
    let mut built = Vec::new();
    built.push(build_usb_uefi_image(release)?);
    built.push(build_usb_bios_image(release)?);
    built.push(build_uefi_image(release)?);
    built.push(build_uefi_iso(release)?);
    built.push(build_image(release)?);
    match build_bios_iso(release) {
        Ok(path) => built.push(path),
        Err(err) => {
            eprintln!("BIOS ISO skipped/failed: {err}");
            eprintln!("BIOS IMG and UEFI ISO/IMG were still created.");
        }
    }
    match build_usb_bios_noapi_image(release) {
        Ok(path) => built.push(path),
        Err(err) => {
            eprintln!("Experimental no-api BIOS image skipped/failed: {err}");
        }
    }
    Ok(built)
}

fn build_bios_iso(release: bool) -> Result<PathBuf> {
    let workspace_root = workspace_root()?;
    let profile = if release { "release" } else { "debug" };
    let out_dir = workspace_root.join("target").join(profile);
    fs::create_dir_all(&out_dir).with_context(|| format!("failed to create {}", out_dir.display()))?;
    let bios_img = build_image(release)?;
    let iso_root = out_dir.join("bios-iso-root");
    let iso_path = out_dir.join("kosmosv9-bios.iso");
    if iso_root.exists() {
        fs::remove_dir_all(&iso_root)
            .with_context(|| format!("failed to clean {}", iso_root.display()))?;
    }
    fs::create_dir_all(&iso_root).with_context(|| format!("failed to create {}", iso_root.display()))?;
    fs::copy(&bios_img, iso_root.join("kosmosv9-bios.img"))
        .with_context(|| "failed to stage BIOS image for ISO")?;

    if let Some(tool) = find_oscdimg() {
        run_checked(
            Command::new(tool)
                .arg("-o")
                .arg("-u2")
                .arg("-udfver102")
                .arg(format!("-bootdata:1#p0,e,b{}", iso_root.join("kosmosv9-bios.img").display()))
                .arg(&iso_root)
                .arg(&iso_path),
            "failed to create experimental BIOS ISO with oscdimg",
        )?;
        println!("Experimental BIOS ISO created at {}", iso_path.display());
        return Ok(iso_path);
    }

    if let Some(tool) = find_tool_in_path("xorriso") {
        run_checked(
            Command::new(tool)
                .arg("-as")
                .arg("mkisofs")
                .arg("-R")
                .arg("-J")
                .arg("-V")
                .arg("KOSMOS_BIOS")
                .arg("-b")
                .arg("kosmosv9-bios.img")
                .arg("-no-emul-boot")
                .arg("-o")
                .arg(&iso_path)
                .arg(&iso_root),
            "failed to create experimental BIOS ISO with xorriso",
        )?;
        println!("Experimental BIOS ISO created at {}", iso_path.display());
        return Ok(iso_path);
    }

    bail!("no tool found for BIOS ISO. Put oscdimg or xorriso in PATH")
}

fn create_uefi_tftp_folder(release: bool, out_dir: &Path) -> Result<()> {
    let workspace_root = workspace_root()?;
    let profile = if release { "release" } else { "debug" };

    run_checked(
        Command::new("cargo")
            .arg("build")
            .arg("--package")
            .arg("kernel")
            .arg("--target")
            .arg("x86_64-unknown-none")
            .args(release.then_some("--release"))
            .current_dir(&workspace_root),
        "failed to build kernel",
    )?;

    let kernel_binary = workspace_root
        .join("target")
        .join("x86_64-unknown-none")
        .join(profile)
        .join(kernel_binary_name());

    let mut boot_config = BootConfig::default();
    boot_config.frame_buffer.minimum_framebuffer_width = Some(800);
    boot_config.frame_buffer.minimum_framebuffer_height = Some(600);
    boot_config.frame_buffer_logging = false;

    let mut builder = UefiBoot::new(&kernel_binary);
    builder.set_boot_config(&boot_config);
    builder
        .create_pxe_tftp_folder(out_dir)
        .with_context(|| format!("failed to create UEFI staging files at {}", out_dir.display()))?;

    Ok(())
}


struct PartitionFile {
    file: File,
    start: u64,
    len: u64,
    pos: u64,
}

impl PartitionFile {
    fn new(file: File, start: u64, len: u64) -> Self {
        Self { file, start, len, pos: 0 }
    }
}

impl Read for PartitionFile {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.len {
            return Ok(0);
        }
        let max = core::cmp::min(buf.len() as u64, self.len - self.pos) as usize;
        self.file.seek(std::io::SeekFrom::Start(self.start + self.pos))?;
        let n = self.file.read(&mut buf[..max])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Write for PartitionFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.pos >= self.len {
            return Ok(0);
        }
        let max = core::cmp::min(buf.len() as u64, self.len - self.pos) as usize;
        self.file.seek(std::io::SeekFrom::Start(self.start + self.pos))?;
        let n = self.file.write(&buf[..max])?;
        self.pos += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl Seek for PartitionFile {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        let next: i128 = match pos {
            std::io::SeekFrom::Start(v) => v as i128,
            std::io::SeekFrom::End(v) => self.len as i128 + v as i128,
            std::io::SeekFrom::Current(v) => self.pos as i128 + v as i128,
        };
        if next < 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "negative partition seek"));
        }
        self.pos = core::cmp::min(next as u64, self.len);
        Ok(self.pos)
    }
}

fn create_efi_usb_hdd_image(release: bool, pxe_dir: &Path, usb_img: &Path) -> Result<()> {
    // Keep the UEFI FAT32 partition entirely BELOW the 64 MiB boot payload
    // boundary. KosmFS lives above that boundary and must never be overwritten.
    const USB_IMG_SIZE: u64 = 64 * 1024 * 1024;
    const UEFI_PARTITION_BYTES: u64 = 40 * 1024 * 1024;
    const PARTITION_LBA: u32 = 2048;
    const BYTES_PER_SECTOR: u64 = 512;

    let workspace_root = workspace_root()?;
    let custom_launcher = build_uefi_custom_launcher(&workspace_root, release)?;
    let bootloader_src = pxe_dir.join("bootloader");
    if !bootloader_src.exists() {
        bail!("UEFI bootloader staging file missing at {}", bootloader_src.display());
    }

    let partition_start = PARTITION_LBA as u64 * BYTES_PER_SECTOR;
    let partition_len = UEFI_PARTITION_BYTES;
    let partition_sectors = (partition_len / BYTES_PER_SECTOR) as u32;

    let mut img = OpenOptions::new()
        .create(true)
        .truncate(true)
        .read(true)
        .write(true)
        .open(usb_img)
        .with_context(|| format!("failed to create {}", usb_img.display()))?;
    img.set_len(USB_IMG_SIZE)
        .with_context(|| format!("failed to size {}", usb_img.display()))?;

    let mut mbr = [0u8; 512];
    // Diagnostic 16-bit BIOS stub: when the firmware mistakenly legacy-boots
    // the UEFI-only SSD, print a useful message instead of a blinking cursor.
    // It never boots an EFI kernel; only the BIOS image uses the BIOS loader.
    let stub: [u8; 32] = [
        0xFA, 0x31, 0xC0, 0x8E, 0xD0, 0xBC, 0x00, 0x7C,
        0xFB, 0xB8, 0xC0, 0x07, 0x8E, 0xD8, 0xBE, 0x20,
        0x00, 0xAC, 0x08, 0xC0, 0x74, 0x06, 0xB4, 0x0E,
        0xCD, 0x10, 0xEB, 0xF5, 0xFA, 0xF4, 0xEB, 0xFD,
    ];
    mbr[..stub.len()].copy_from_slice(&stub);
    const LEGACY_WARNING: &[u8] = b"KosmOS UEFI image: choose UEFI SSD, not Legacy/CSM.\r\n\0";
    mbr[32..32 + LEGACY_WARNING.len()].copy_from_slice(LEGACY_WARNING);
    // One bootable FAT32-LBA partition. This is friendlier to real thin-client
    // firmware than the old superfloppy FAT image.
    let e = 446usize;
    mbr[e] = 0x80; // bootable/active for older firmware
    mbr[e + 1] = 0x00;
    mbr[e + 2] = 0x02;
    mbr[e + 3] = 0x00;
    mbr[e + 4] = 0x0C; // FAT32 LBA
    mbr[e + 5] = 0xFE;
    mbr[e + 6] = 0xFF;
    mbr[e + 7] = 0xFF;
    mbr[e + 8..e + 12].copy_from_slice(&PARTITION_LBA.to_le_bytes());
    mbr[e + 12..e + 16].copy_from_slice(&partition_sectors.to_le_bytes());
    // The BIOS installer format still exists separately. UEFI's raw image
    // has its own marker and size, so the native storage driver can validate
    // the complete FAT32 partition before copying any bytes to the SSD.
    let boot_sectors: u32 = PARTITION_LBA + partition_sectors;
    if boot_sectors >= 128 * 1024 { bail!("UEFI FAT exceeds KosmFS start guard"); }
    mbr[416..420].copy_from_slice(b"K64B");
    mbr[420..424].copy_from_slice(&boot_sectors.to_le_bytes());
    mbr[432..440].copy_from_slice(b"KOSUSB82");
    let version_code: u32 = version::IMAGE_TAG;
    mbr[440..444].copy_from_slice(&version_code.to_le_bytes());
    mbr[444..446].copy_from_slice(b"K8");
    mbr[510] = 0x55;
    mbr[511] = 0xAA;
    img.seek(std::io::SeekFrom::Start(0))?;
    img.write_all(&mbr)?;
    img.flush()?;

    let mut part = PartitionFile::new(img, partition_start, partition_len);
    fatfs::format_volume(&mut part, FormatVolumeOptions::new()
        .fat_type(fatfs::FatType::Fat32)
        .bytes_per_cluster(512)
        .volume_label(*b"KOSMOS_USB "))
        .context("failed to format USB UEFI FAT partition")?;
    part.seek(std::io::SeekFrom::Start(0))?;

    let fs = FileSystem::new(part, FsOptions::new()).context("failed to open USB FAT partition")?;
    let root = fs.root_dir();
    root.create_dir("EFI").ok();
    let efi_dir = root.open_dir("EFI").context("failed to open EFI dir")?;
    efi_dir.create_dir("BOOT").ok();
    let boot_dir = efi_dir.open_dir("BOOT").context("failed to open EFI/BOOT dir")?;

    copy_host_file_into_fat(&custom_launcher, &boot_dir, "BOOTX64.EFI")?;
    copy_host_file_into_fat(&bootloader_src, &root, "bootloader")?;
    for entry in fs::read_dir(pxe_dir).with_context(|| format!("failed to read {}", pxe_dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.eq_ignore_ascii_case("bootloader") {
            continue;
        }
        copy_host_file_into_fat(&path, &root, name)?;
    }
    copy_host_file_into_fat(&bootloader_src, &boot_dir, "KOSMOSLDR.EFI")?;
    // Exact DOS 8.3 file name KOSUSB82.TAG: the installed SSD receives
    // KOSHD82.TAG only after payload and KosmFS have been verified.
    {
        use std::io::Write as _;
        let mut tag = root.create_file("KOSUSB82.TAG")?;
        tag.write_all(b"KOSUSB82\nFORMAT=UEFI_FILE_INSTALL_V1\n")?;
    }
    copy_builtin_apps_into_fat(&workspace_root, &root)?;

    println!("KosmOS v9.2.5 hardware USB UEFI-HDD image created.");
    println!("  Image:      {}", usb_img.display());
    println!("  Layout:     MBR + active FAT32-LBA partition");
    println!("  UEFI path:  /EFI/BOOT/BOOTX64.EFI");
    println!("  Verified installer: bounded FAT32 partition below 64 MiB; marker KOSUSB82/K8.");
    println!("  WARNING: raw/DD flash overwrites the selected USB stick, NEVER the PC SSD.");
    Ok(())
}

fn create_efi_boot_image(release: bool, pxe_dir: &Path, efi_boot_img: &Path) -> Result<()> {
    const EFI_IMG_SIZE: u64 = 16 * 1024 * 1024;

    let workspace_root = workspace_root()?;
    let custom_launcher = build_uefi_custom_launcher(&workspace_root, release)?;

    let bootloader_src = pxe_dir.join("bootloader");
    if !bootloader_src.exists() {
        bail!(
            "UEFI bootloader staging file missing at {}",
            bootloader_src.display()
        );
    }

    let img = OpenOptions::new()
        .create(true)
        .truncate(true)
        .read(true)
        .write(true)
        .open(efi_boot_img)
        .with_context(|| format!("failed to create {}", efi_boot_img.display()))?;
    img.set_len(EFI_IMG_SIZE)
        .with_context(|| format!("failed to size {}", efi_boot_img.display()))?;

    fatfs::format_volume(&img, FormatVolumeOptions::new().volume_label(*b"KOSMOS_UEFI"))
        .context("failed to format UEFI FAT image")?;

    let fs = FileSystem::new(&img, FsOptions::new()).context("failed to open formatted FAT image")?;
    let root = fs.root_dir();
    root.create_dir("EFI").ok();
    let efi_dir = root.open_dir("EFI").context("failed to open EFI dir")?;
    efi_dir.create_dir("BOOT").ok();
    let boot_dir = efi_dir.open_dir("BOOT").context("failed to open EFI/BOOT dir")?;

    // UEFI executes EFI/BOOT/BOOTX64.EFI. Put the KosmOS custom screen there.
    // The real bootloader-api UEFI payload must stay at the original root path
    // named "bootloader" because that loader expects to find its generated
    // kernel/config payloads relative to that root PXE-style layout.
    copy_host_file_into_fat(&custom_launcher, &boot_dir, "BOOTX64.EFI")?;
    copy_host_file_into_fat(&bootloader_src, &root, "bootloader")?;

    println!("KosmOS v8 custom UEFI bootloader installed into ISO FAT image.");
    println!("  Custom EFI: {}", custom_launcher.display());
    println!("  Original bootloader-api loader saved as: /bootloader");

    // Copy every generated bootloader-api payload to the FAT root exactly as
    // create_pxe_tftp_folder produced it. This preserves the v6 UEFI layout and
    // fixes the bootloader-api panic: 'Failed to load kernel'.
    for entry in fs::read_dir(pxe_dir).with_context(|| format!("failed to read {}", pxe_dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.eq_ignore_ascii_case("bootloader") {
            continue;
        }
        copy_host_file_into_fat(&path, &root, name)?;
    }

    // Compatibility copies are harmless, but the custom UEFI screen does NOT
    // chainload them. It chainloads /bootloader above.
    copy_host_file_into_fat(&bootloader_src, &boot_dir, "KOSMOSLDR.EFI")?;
    copy_builtin_apps_into_fat(&workspace_root, &root)?;

    Ok(())
}


fn build_uefi_custom_launcher(workspace_root: &Path, release: bool) -> Result<PathBuf> {
    let profile = if release { "release" } else { "debug" };

    run_checked(
        Command::new("rustup")
            .arg("target")
            .arg("add")
            .arg("x86_64-unknown-uefi")
            .current_dir(workspace_root),
        "failed to install Rust UEFI target x86_64-unknown-uefi",
    )?;

    run_checked(
        Command::new("cargo")
            .arg("build")
            .arg("--package")
            .arg("uefi_custom_boot")
            .arg("--target")
            .arg("x86_64-unknown-uefi")
            .args(release.then_some("--release"))
            .current_dir(workspace_root),
        "failed to build custom UEFI BOOTX64.EFI launcher",
    )?;

    let efi = workspace_root
        .join("target")
        .join("x86_64-unknown-uefi")
        .join(profile)
        .join("uefi_custom_boot.efi");
    if !efi.exists() {
        bail!("custom UEFI launcher was not created at {}", efi.display());
    }
    Ok(efi)
}

fn copy_builtin_apps_into_fat<T: Read + Write + Seek>(workspace_root: &Path, root: &fatfs::Dir<'_, T>) -> Result<()> {
    if let Ok(games) = root.create_dir("GAMES") {
        let snake = workspace_root.join("apps").join("snake.xc");
        if snake.exists() {
            copy_host_file_into_fat(&snake, &games, "snake.xc")?;
        }
    } else if let Ok(games) = root.open_dir("GAMES") {
        let snake = workspace_root.join("apps").join("snake.xc");
        if snake.exists() {
            let _ = copy_host_file_into_fat(&snake, &games, "snake.xc");
        }
    }
    Ok(())
}

fn copy_host_file_into_fat<T: Read + Write + Seek>(
    host_path: &Path,
    target_dir: &fatfs::Dir<'_, T>,
    target_name: &str,
) -> Result<()> {
    let mut src = File::open(host_path)
        .with_context(|| format!("failed to open {}", host_path.display()))?;
    let mut data = Vec::new();
    src.read_to_end(&mut data)
        .with_context(|| format!("failed to read {}", host_path.display()))?;

    let mut dst = target_dir
        .create_file(target_name)
        .with_context(|| format!("failed to create '{}' in FAT image", target_name))?;
    dst.truncate().context("failed to truncate FAT file before write")?;
    dst.write_all(&data)
        .with_context(|| format!("failed to write '{}' into FAT image", target_name))?;
    Ok(())
}

fn create_iso_from_root(root_dir: &Path, iso_path: &Path) -> Result<()> {
    if let Some(tool) = find_tool_in_path("xorriso") {
        run_checked(
            Command::new(tool)
                .arg("-as")
                .arg("mkisofs")
                .arg("-R")
                .arg("-J")
                .arg("-V")
                .arg("KOSMOS_UEFI")
                .arg("-eltorito-alt-boot")
                .arg("-e")
                .arg("efiboot.img")
                .arg("-no-emul-boot")
                .arg("-o")
                .arg(iso_path)
                .arg(root_dir),
            "failed to create ISO with xorriso",
        )?;
        return Ok(());
    }

    if let Some(tool) = find_tool_in_path("mkisofs") {
        run_checked(
            Command::new(tool)
                .arg("-R")
                .arg("-J")
                .arg("-V")
                .arg("KOSMOS_UEFI")
                .arg("-eltorito-alt-boot")
                .arg("-e")
                .arg("efiboot.img")
                .arg("-no-emul-boot")
                .arg("-o")
                .arg(iso_path)
                .arg(root_dir),
            "failed to create ISO with mkisofs",
        )?;
        return Ok(());
    }

    if let Some(tool) = find_tool_in_path("genisoimage") {
        run_checked(
            Command::new(tool)
                .arg("-R")
                .arg("-J")
                .arg("-V")
                .arg("KOSMOS_UEFI")
                .arg("-eltorito-alt-boot")
                .arg("-e")
                .arg("efiboot.img")
                .arg("-no-emul-boot")
                .arg("-o")
                .arg(iso_path)
                .arg(root_dir),
            "failed to create ISO with genisoimage",
        )?;
        return Ok(());
    }

    if let Some(tool) = find_tool_in_path("oscdimg") {
        run_checked(
            Command::new(tool)
                .arg("-o")
                .arg("-u2")
                .arg("-udfver102")
                .arg(format!("-bootdata:1#pEF,e,b{}", root_dir.join("efiboot.img").display()))
                .arg(root_dir)
                .arg(iso_path),
            "failed to create ISO with oscdimg",
        )?;
        return Ok(());
    }

    bail!(
        "no ISO builder found in PATH. Install one of: xorriso, mkisofs, genisoimage, oscdimg"
    )
}

fn find_tool_in_path(name: &str) -> Option<PathBuf> {
    if name.eq_ignore_ascii_case("oscdimg") {
        return find_oscdimg();
    }

    let status = Command::new(name).arg("--version").status().ok()?;
    status.success().then(|| PathBuf::from(name))
}

fn find_oscdimg() -> Option<PathBuf> {
    if let Ok(path) = env::var("OSCDIMG_PATH") {
        let p = PathBuf::from(path);
        if p.exists() {
            return Some(p);
        }
    }
    if Command::new("oscdimg").arg("-?").status().is_ok() {
        return Some(PathBuf::from("oscdimg"));
    }
    if cfg!(windows) {
        let candidates = [
            r"C:\Program Files (x86)\Windows Kits\10\Assessment and Deployment Kit\Deployment Tools\amd64\Oscdimg\oscdimg.exe",
            r"C:\Program Files (x86)\Windows Kits\10\Assessment and Deployment Kit\Deployment Tools\x86\Oscdimg\oscdimg.exe",
            r"C:\Program Files (x86)\Windows Kits\11\Assessment and Deployment Kit\Deployment Tools\amd64\Oscdimg\oscdimg.exe",
            r"C:\Program Files (x86)\Windows Kits\11\Assessment and Deployment Kit\Deployment Tools\x86\Oscdimg\oscdimg.exe",
        ];
        for candidate in candidates {
            let p = PathBuf::from(candidate);
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}



fn run_qemu_uefi_iso(iso_path: &Path) -> Result<()> {
    let data_path = select_data_image_path(iso_path.parent().context("ISO path has no parent")?)?;
    ensure_data_image(&data_path)?;

    let qemu =
        find_qemu().context("failed to find qemu-system-x86_64; set QEMU_PATH or add QEMU to PATH")?;

    let ovmf_code = find_ovmf_code().context(
        "failed to find OVMF firmware; set OVMF_CODE_PATH to OVMF_CODE.fd or install UEFI firmware",
    )?;

    let mut cmd = Command::new(qemu);
    cmd.arg("-machine")
        .arg("pc")
        .arg("-m")
        .arg("1024M")
        .arg("-smp")
        .arg("4")
        .arg("-cpu")
        .arg("qemu64")
        .arg("-drive")
        .arg(format!(
            "if=pflash,format=raw,readonly=on,file={}",
            ovmf_code.display()
        ))
        .arg("-drive")
        .arg(format!(
            "if=ide,index=0,media=disk,format=raw,file={}",
            data_path.display()
        ))
        .arg("-drive")
        .arg(format!(
            "if=ide,index=2,media=cdrom,format=raw,file={}",
            iso_path.display()
        ))
        .arg("-boot")
        .arg("d")
        .arg("-vga")
        .arg("std")
        .arg("-serial")
        .arg("stdio")
        .arg("-display")
        .arg("default")
        ; // BlueGUI 2.47: allow real QEMU reboot/shutdown while testing.

    run_checked(&mut cmd, "failed to start qemu-system-x86_64 with custom UEFI ISO")?;
    Ok(())
}

fn run_qemu_uefi(image_path: &Path) -> Result<()> {
    let data_path = select_data_image_path(image_path.parent().context("image path has no parent")?)?;
    ensure_data_image(&data_path)?;

    let qemu =
        find_qemu().context("failed to find qemu-system-x86_64; set QEMU_PATH or add QEMU to PATH")?;

    let ovmf_code = find_ovmf_code().context(
        "failed to find OVMF firmware; set OVMF_CODE_PATH to OVMF_CODE.fd or install UEFI firmware",
    )?;

    run_checked(
        Command::new(qemu)
            .arg("-machine")
            .arg("pc")
            .arg("-m")
            .arg("1024M")
            .arg("-smp")
            .arg("4")
            .arg("-cpu")
            .arg("qemu64")
            .arg("-drive")
            .arg(format!(
                "if=pflash,format=raw,readonly=on,file={}",
                ovmf_code.display()
            ))
            .arg("-drive")
            .arg(format!("if=ide,index=0,media=disk,format=raw,file={}", data_path.display()))
            .arg("-drive")
            .arg(format!("if=ide,index=1,media=disk,format=raw,file={}", image_path.display()))
            .arg("-boot")
            .arg("c")
            .arg("-vga")
            .arg("std")
            .arg("-serial")
            .arg("stdio")
            .arg("-display")
            .arg("default"),
        "failed to start qemu-system-x86_64 in UEFI mode",
    )?;

    Ok(())
}

fn select_data_image_path(default_dir: &Path) -> Result<PathBuf> {
    if let Ok(path) = env::var("KOSMOS_DATA_IMG") {
        let p = PathBuf::from(path);
        if let Some(parent) = p.parent() { fs::create_dir_all(parent).ok(); }
        return Ok(p);
    }

    println!("KosmOS Datenlaufwerk fuer die VM waehlen:");
    println!("  [Enter] Projektordner: {}", default_dir.join("kosmos-data.img").display());
    println!("  C       C:\\kosmos-data.img");
    println!("  D       D:\\kosmos-data.img");
    print!("Auswahl: ");
    let _ = std::io::stdout().flush();

    let mut input = String::new();
    let _ = std::io::stdin().read_line(&mut input);
    let choice = input.trim().trim_end_matches(':').to_ascii_uppercase();

    let path = if choice == "C" || choice == "D" {
        let root = format!("{}:\\", choice);
        let root_path = PathBuf::from(&root);
        if !root_path.exists() {
            println!("Laufwerk {} existiert nicht, benutze Projektordner.", root);
            default_dir.join("kosmos-data.img")
        } else {
            root_path.join("kosmos-data.img")
        }
    } else {
        default_dir.join("kosmos-data.img")
    };

    println!("Daten-Image: {}", path.display());
    if let Some(parent) = path.parent() { fs::create_dir_all(parent).ok(); }
    Ok(path)
}

fn find_qemu() -> Result<PathBuf> {
    if let Ok(path) = env::var("QEMU_PATH") {
        let candidate = PathBuf::from(path);
        if candidate.exists() {
            return Ok(candidate);
        }
    }

    if let Ok(path) = env::var("QEMU") {
        let candidate = PathBuf::from(path);
        if candidate.exists() {
            return Ok(candidate);
        }
    }

    if cfg!(windows) {
        let candidates = [
            r"C:\Program Files\qemu\qemu-system-x86_64.exe",
            r"C:\Program Files\QEMU\qemu-system-x86_64.exe",
            r"C:\Program Files (x86)\qemu\qemu-system-x86_64.exe",
            r"C:\msys64\mingw64\bin\qemu-system-x86_64.exe",
        ];

        for candidate in candidates {
            let path = PathBuf::from(candidate);
            if path.exists() {
                return Ok(path);
            }
        }
    }

    Ok(PathBuf::from("qemu-system-x86_64"))
}

fn find_ovmf_code() -> Result<PathBuf> {
    if let Ok(path) = env::var("OVMF_CODE_PATH") {
        let candidate = PathBuf::from(path);
        if candidate.exists() {
            return Ok(candidate);
        }
    }

    if cfg!(windows) {
        let candidates = [
            r"C:\Program Files\qemu\share\edk2-x86_64-code.fd",
            r"C:\Program Files\qemu\share\OVMF\OVMF_CODE.fd",
            r"C:\Program Files\qemu\share\OVMF.fd",
            r"C:\msys64\mingw64\share\edk2-ovmf\x64\OVMF_CODE.fd",
        ];

        for candidate in candidates {
            let path = PathBuf::from(candidate);
            if path.exists() {
                return Ok(path);
            }
        }
    }

    bail!("OVMF firmware not found")
}

fn run_checked(command: &mut Command, context: &str) -> Result<ExitStatus> {
    let status = command.status().with_context(|| context.to_string())?;
    if !status.success() {
        bail!("{context}: exit status {status}");
    }

    Ok(status)
}

fn workspace_root() -> Result<PathBuf> {
    // Never use env!("CARGO_MANIFEST_DIR") here. That would forever point to
    // the previous release if an xtask executable were reused with a new tree.
    // All official .bat launchers cd to their own script directory first.
    let mut dir = env::current_dir().context("cannot resolve xtask working directory")?;
    loop {
        if dir.join("Cargo.toml").is_file()
            && dir.join("kernel").join("src").join("version.rs").is_file()
            && dir.join("xtask").join("Cargo.toml").is_file()
        {
            return Ok(dir);
        }
        if !dir.pop() { break; }
    }
    bail!("KosmOS workspace not found from the current directory. Run from the 9.2.5 project root (or its subdirectory).")
}

fn check_build_identity(root: &Path) -> Result<()> {
    // The Rust constant version::IMAGE_TAG is compiled into xtask. Detect a
    // stale executable BEFORE it writes even a single wrong-version image.
    let version_source = fs::read_to_string(root.join("kernel/src/version.rs"))
        .context("cannot read kernel/src/version.rs")?;
    let expected = format!("\"{}\"", version::TEXT);
    let contains_release = version_source.lines().any(|line|
        line.trim_start().starts_with("pub const TEXT:") && line.contains(&expected)
    );
    if !contains_release {
        bail!("xtask binary is from KosmOS {}, but {} has a different release version. Rebuild xtask in this tree (cargo clean -p xtask; cargo xtask ...). No image was written.",
            version::TEXT, root.display());
    }
    Ok(())
}

fn kernel_binary_name() -> &'static str {
    "kernel"
}

fn ensure_data_image(path: &Path) -> Result<()> {
    const DATA_IMAGE_SIZE: u64 = 800 * 1024 * 1024; // 800 MB

    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .with_context(|| format!("failed to open data image {}", path.display()))?;

    let size = file
        .metadata()
        .with_context(|| format!("failed to stat data image {}", path.display()))?
        .len();
    if size == 0 {
        file.set_len(DATA_IMAGE_SIZE)
            .with_context(|| format!("failed to size data image {}", path.display()))?;
    }

    Ok(())
}
