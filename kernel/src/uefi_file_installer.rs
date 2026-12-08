//! File-copy FAT32 UEFI setup installer.
//! Reads INSTALL.K8 from a standard MBR/FAT32 USB volume using the native USB
//! mass-storage driver; installs the bounded *verified* UEFI boot payload to
//! the separate AHCI SSD only after an explicit setup confirmation.
//! The legacy BIOS installer is untouched.
use crate::{ahci, storage, usb_hid};
use storage::FsError;

const SECTOR: usize = 512;
const MBR_TAG: &[u8; 8] = b"KOSUSB82";
const FILE_TAG: &[u8; 8] = b"KOSUSB82";
const INSTALL_FILE: &[u8; 11] = b"INSTALL K8 ";
const BLOCK_FILE: &[u8; 11] = b"BLOCKS  K8 ";
const TAG_FILE: &[u8; 11] = b"KOSUSB82TAG";
const INSTALLED_FILE: &[u8; 11] = b"KOSHD82 TAG";
const MAX_INSTALL_SECTORS: u32 = 128 * 1024; // 64 MiB, KosmFS begins afterwards
const fn crc32_table() -> [u32; 256] {
    let mut table=[0u32;256];
    let mut i=0usize;
    while i<256 {
        let mut c=i as u32;
        let mut j=0;
        while j<8 {
            c=(c>>1)^if c&1!=0 {0xEDB8_8320} else {0};
            j+=1;
        }
        table[i]=c;
        i+=1;
    }
    table
}
const CRC32_TABLE:[u32;256]=crc32_table();
fn crc32_update(mut crc:u32, bytes:&[u8]) ->u32 {
    for &b in bytes { crc=(crc>>8)^CRC32_TABLE[((crc^b as u32)&255) as usize]; }
    crc
}
fn hex_byte(b:u8)->Option<u32> {
    match b { b'0'..=b'9'=>Some((b-b'0')as u32), b'a'..=b'f'=>Some((b-b'a'+10)as u32), b'A'..=b'F'=>Some((b-b'A'+10)as u32), _=>None }
}


fn le16(s: &[u8], at: usize) -> u16 { u16::from_le_bytes([s[at], s[at+1]]) }
fn le32(s: &[u8], at: usize) -> u32 { u32::from_le_bytes([s[at],s[at+1],s[at+2],s[at+3]]) }
fn usb_read(lba: u32, buf: &mut [u8;SECTOR]) -> Result<(), FsError> {
    if !usb_hid::mass_storage_read_sector_stable(lba,buf) { return Err(FsError::Io); }
    Ok(())
}

#[derive(Clone, Copy)]
struct Fat {
    part_start:u32, part_sectors:u32,
    fat_start:u32, data_start:u32,
    sectors_per_fat:u32, spc:u32, clusters:u32, root:u32,
}
#[derive(Clone, Copy)]
struct FileInfo { first:u32, size:u32 }

impl Fat {
    fn open() -> Result<Self, FsError> {
        if !usb_hid::mass_storage_ready() { return Err(FsError::NoDisk); }
        let mut sec=[0u8;SECTOR];
        usb_read(0,&mut sec)?;
        if sec[510]!=0x55 || sec[511]!=0xAA { return Err(FsError::Io); }
        let capacity=usb_hid::mass_storage_block_count();
        let mut partition=None;
        for idx in 0..4 {
            let off=446+idx*16;
            if sec[off+4]!=0x0B && sec[off+4]!=0x0C {continue;}
            let start=le32(&sec,off+8);
            let size=le32(&sec,off+12);
            if start<1 || size<1 || start.checked_add(size).map(|x| x>capacity).unwrap_or(true) {continue;}
            partition=Some((start,size)); break;
        }
        let (start,length)=partition.ok_or(FsError::NoDisk)?;
        usb_read(start,&mut sec)?;
        let spc=sec[13] as u32;
        let reserved=le16(&sec,14) as u32;
        let fats=sec[16] as u32;
        let spf=le32(&sec,36);
        let total=le32(&sec,32);
        let root=le32(&sec,44);
        if le16(&sec,11)!=512 || spc==0 || spc>128 || (spc & (spc-1))!=0
            || reserved==0 || fats==0 || spf==0 || total>length || total<100
            || le16(&sec,17)!=0 || le16(&sec,22)!=0
            || sec[510]!=0x55 || sec[511]!=0xAA {return Err(FsError::Io);}
        let fat_sectors=fats.checked_mul(spf).ok_or(FsError::Io)?;
        let data_relative=reserved.checked_add(fat_sectors).ok_or(FsError::Io)?;
        if data_relative>=total {return Err(FsError::Io);}
        let clusters=(total-data_relative)/spc;
        if clusters<65525 || root<2 || root>=clusters+2 {return Err(FsError::Io);}
        let fat_start=start.checked_add(reserved).ok_or(FsError::Io)?;
        let data_start=start.checked_add(data_relative).ok_or(FsError::Io)?;
        Ok(Self {part_start:start,part_sectors:length,fat_start,data_start,sectors_per_fat:spf,spc,clusters,root})
    }
    fn cluster_lba(&self,cluster:u32)->Result<u32,FsError> {
        if cluster<2 || cluster>=self.clusters+2 {return Err(FsError::Io);}
        let lba=self.data_start.checked_add((cluster-2).checked_mul(self.spc).ok_or(FsError::Io)?).ok_or(FsError::Io)?;
        if lba.checked_add(self.spc).map(|x|x>self.part_start+self.part_sectors).unwrap_or(true){return Err(FsError::Io);}
        Ok(lba)
    }
    fn next(&self,cluster:u32)->Result<Option<u32>,FsError> {
        if cluster<2 || cluster>=self.clusters+2 {return Err(FsError::Io);}
        let idx=cluster.checked_mul(4).ok_or(FsError::Io)?;
        if idx/512 >= self.sectors_per_fat {return Err(FsError::Io);}
        let mut sec=[0u8;SECTOR];
        usb_read(self.fat_start+idx/512,&mut sec)?;
        let next=le32(&sec,(idx%512) as usize)&0x0fff_ffff;
        if next>=0x0fff_fff8 {Ok(None)}
        else if next<2 || next>=self.clusters+2 {Err(FsError::Io)}
        else {Ok(Some(next))}
    }
    fn root_file(&self,name:&[u8;11])->Result<FileInfo,FsError> {
        let mut cluster=self.root;
        for _ in 0..self.clusters {
            let first=self.cluster_lba(cluster)?;
            for s in 0..self.spc {
                let mut sec=[0u8;SECTOR];
                usb_read(first+s,&mut sec)?;
                for entry in sec.chunks_exact(32) {
                    if entry[0]==0 {return Err(FsError::NotFound);}
                    if entry[0]==0xe5 || entry[11]==0x0f || entry[11]&0x08!=0 {continue;}
                    if &entry[..11]==&name[..] && entry[11]&0x10==0 {
                        let first=((le16(entry,20) as u32)<<16)|(le16(entry,26) as u32);
                        let size=le32(entry,28);
                        if size==0 || first<2 || first>=self.clusters+2 {return Err(FsError::Io);}
                        return Ok(FileInfo{first,size});
                    }
                }
            }
            cluster=self.next(cluster)?.ok_or(FsError::NotFound)?;
        }
        Err(FsError::Io)
    }
    fn read_prefix(&self, file:FileInfo, out:&mut [u8;SECTOR]) ->Result<(),FsError> {
        if file.size<8 {return Err(FsError::Io);}
        usb_read(self.cluster_lba(file.first)?,out)
    }
}

// Walk FAT32 extents once; cache the active FAT sector (128 links per
// 512-byte sector) and coalesce up to 4 consecutive data sectors into one
// verified USB BOT/SCSI READ(10). A fragmented payload also works correctly.
struct PayloadCursor<'a> {
    fat:&'a Fat,
    cluster:u32,
    offset:u32,
    cache_lba:u32,
    cache:[u8;SECTOR],
}
impl<'a> PayloadCursor<'a> {
    fn new(fat:&'a Fat, first:u32)->Self {
        Self{fat,cluster:first,offset:0,cache_lba:u32::MAX,cache:[0u8;SECTOR]}
    }
    fn one_lba(&mut self)->Result<u32,FsError> {
        if self.offset==self.fat.spc {
            let idx=self.cluster.checked_mul(4).ok_or(FsError::Io)?;
            if idx/512>=self.fat.sectors_per_fat {return Err(FsError::Io);}
            let fat_lba=self.fat.fat_start+idx/512;
            if self.cache_lba!=fat_lba {
                usb_read(fat_lba,&mut self.cache)?;
                self.cache_lba=fat_lba;
            }
            let next=le32(&self.cache,(idx%512)as usize)&0x0fff_ffff;
            if next<2 || next>=self.fat.clusters+2 {return Err(FsError::Io);}
            self.cluster=next;
            self.offset=0;
        }
        let result=self.fat.cluster_lba(self.cluster)?.checked_add(self.offset).ok_or(FsError::Io)?;
        self.offset+=1;
        Ok(result)
    }
    fn skip(&mut self, sectors:usize)->Result<(),FsError> {
        // Traverse the file's FAT chain, but do not read unchanged data
        // sectors over USB. Only FAT metadata may be fetched when needed.
        for _ in 0..sectors {let _=self.one_lba()?;}
        Ok(())
    }
    fn read(&mut self,out:&mut[u8])->Result<(),FsError> {
        if out.is_empty() || out.len()>2048 || out.len()%SECTOR!=0 {return Err(FsError::Io);}
        let count=out.len()/SECTOR;
        let mut lbas=[0u32;4];
        for i in 0..count {lbas[i]=self.one_lba()?;}
        let mut i=0usize;
        while i<count {
            let mut blocks=1usize;
            while i+blocks<count && lbas[i+blocks]==lbas[i+blocks-1]+1 {blocks+=1;}
            let start=i*SECTOR;
            let end=(i+blocks)*SECTOR;
            if !usb_hid::mass_storage_read_blocks_stable(lbas[i],blocks as u16,&mut out[start..end]) {
                return Err(FsError::Io);
            }
            i+=blocks;
        }
        Ok(())
    }
}

fn valid_source(fat:&Fat)->Result<(FileInfo,u32),FsError> {
    let tag=fat.root_file(TAG_FILE)?;
    let mut sec=[0u8;SECTOR];
    fat.read_prefix(tag,&mut sec)?;
    if &sec[..8]!=&FILE_TAG[..] {return Err(FsError::Io);}
    let payload=fat.root_file(INSTALL_FILE)?;
    if payload.size<2049*512 || payload.size>64*1024*1024 || payload.size%512!=0 {return Err(FsError::Io);}
    fat.read_prefix(payload,&mut sec)?;
    if &sec[432..440]!=MBR_TAG || &sec[416..420]!=b"K64B"
        || &sec[444..446]!=b"K8" || sec[510]!=0x55 || sec[511]!=0xAA
        || sec[450]!=0x0c || le32(&sec,454)!=2048 {return Err(FsError::Io);}
    let count=le32(&sec,420);
    if count<2049 || count>MAX_INSTALL_SECTORS {return Err(FsError::Io);}
    let partition_end=2048u32.checked_add(le32(&sec,458)).ok_or(FsError::Io)?;
    if partition_end!=count || count as u64*512!=payload.size as u64 {return Err(FsError::Io);}
    Ok((payload,count))
}

/// Verify integrity of the complete boot payload BEFORE touching the AHCI SSD.
/// The checksum is supplied by the host builder's tag file; it guards against
/// transfer/media corruption (not a cryptographic signature).
fn verify_boot_checksum(fat:&Fat,payload:FileInfo,sectors:u32)->Result<(),FsError> {
    let tag=fat.root_file(TAG_FILE)?;
    let mut t=[0u8;SECTOR];
    fat.read_prefix(tag,&mut t)?;
    // KOSUSB82\nCRC32=XXXXXXXX\n
    if &t[..15]!=&b"KOSUSB82\nCRC32="[..] {return Err(FsError::Io);}
    let mut expected=0u32;
    for &c in &t[15..23] {expected=(expected<<4)|hex_byte(c).ok_or(FsError::Io)?;}
    if t[23]!=b'\n' {return Err(FsError::Io);}
    let mut cursor=PayloadCursor::new(fat,payload.first);
    let mut crc=0xffff_ffffu32;
    let mut buf=[0u8;2048];
    let mut n=0u32;
    while n<sectors {
        let blocks=core::cmp::min(4,sectors-n) as usize;
        cursor.read(&mut buf[..blocks*SECTOR])?;
        crc=crc32_update(crc,&buf[..blocks*SECTOR]);
        n+=blocks as u32;
        if n%16384==0 || n==sectors {
            crate::console::write_fmt(format_args!("Installer checksum: {} / {} sectors\n",n,sectors));
        }
    }
    if !crc!=expected {return Err(FsError::Io);}
    Ok(())
}

// Validate the compact block index before any SSD update write.
// This CRC protects against accidental corruption. It is not an authenticated
// digital signature and is only for the physically trusted USB update medium.
fn block_index(fat:&Fat,sectors:u32)->Result<FileInfo,FsError> {
    let file=fat.root_file(BLOCK_FILE)?;
    let chunks=(sectors+7)/8;
    if file.size!=20+chunks*4 {return Err(FsError::Io);}
    let mut h=[0u8;SECTOR];
    fat.read_prefix(file,&mut h)?;
    if &h[..8]!=b"K8BLK001" || le32(&h,8)!=sectors || le32(&h,12)!=chunks {
        return Err(FsError::Io);
    }
    let mut tag=[0u8;SECTOR];
    fat.read_prefix(fat.root_file(TAG_FILE)?,&mut tag)?;
    if &tag[24..33]!=b"BLOCKCRC=" || tag[41]!=b'\n' {return Err(FsError::Io);}
    let mut expected=0u32;
    for &c in &tag[33..41] {expected=(expected<<4)|hex_byte(c).ok_or(FsError::Io)?;}
    let mut cursor=PayloadCursor::new(fat,file.first);
    let mut buf=[0u8;SECTOR];
    let mut remain=file.size as usize;
    let mut crc=0xffff_ffffu32;
    while remain>0 {
        cursor.read(&mut buf)?;
        let n=remain.min(SECTOR);
        crc=crc32_update(crc,&buf[..n]);
        remain-=n;
    }
    if !crc!=expected {return Err(FsError::Io);}
    Ok(file)
}

fn install_changed_blocks(fat:&Fat,payload:FileInfo,sectors:u32,index:FileInfo)->Result<(),FsError> {
    let mut data=PayloadCursor::new(fat,payload.first);
    let mut meta=PayloadCursor::new(fat,index.first);
    let mut sector_buf=[0u8;SECTOR];
    meta.read(&mut sector_buf)?;
    let mut meta_pos=20usize;
    let mut offset=0u32;
    let mut unchanged=0u32;
    let mut written=0u32;
    let mut buf=[0u8;4096];
    let mut disk=[0u8;SECTOR];
    crate::setup_visual::start(0);
    while offset<sectors {
        let n=(sectors-offset).min(8) as usize;
        if meta_pos+4>SECTOR {
            meta.read(&mut sector_buf)?;
            meta_pos=0;
        }
        let wanted=le32(&sector_buf,meta_pos);
        meta_pos+=4;
        let mut crc=0xffff_ffffu32;
        for i in 0..n {
            if !ahci::read_sector_stable(u64::from(offset+i as u32),&mut disk){return Err(FsError::Io);}
            if offset==0 && i==0 {
                // SSD keeps installed marker/type but the source digest is
                // of its original USB image. Normalize for comparison only.
                disk[432..440].copy_from_slice(b"KOSUSB82");
                disk[450]=0x0c;
            }
            crc=crc32_update(crc,&disk);
        }
        if !crc==wanted {
            data.skip(n)?;
            unchanged+=n as u32;
        } else {
            // Fetch only the differing 4-KiB blocks from USB and verify each
            // against the prevalidated index before making SSD changes.
            for part in 0..((n+3)/4) {
                let blocks=(n-part*4).min(4);
                data.read(&mut buf[part*2048..part*2048+blocks*SECTOR])?;
            }
            if !crc32_update(0xffff_ffff,&buf[..n*SECTOR])!=wanted {return Err(FsError::Io);}
            for i in 0..n {
                let lba=offset+i as u32;
                if lba==0 {unchanged+=1;continue;}
                let mut wanted_sec=[0u8;SECTOR];
                wanted_sec.copy_from_slice(&buf[i*SECTOR..(i+1)*SECTOR]);
                if !ahci::read_sector_stable(u64::from(lba),&mut disk){return Err(FsError::Io);}
                if wanted_sec==disk {unchanged+=1;continue;}
                if !ahci::write_sector_readback(u64::from(lba),&wanted_sec){return Err(FsError::Io);}
                written+=1;
                if written%128==0 && !ahci::flush_cache(){return Err(FsError::Io);}
            }
        }
        offset+=n as u32;
        crate::setup_visual::progress(offset as u64,sectors as u64);
    }
    crate::setup_visual::stage(2);
    if !ahci::flush_cache(){return Err(FsError::Io);}
    crate::console::write_fmt(format_args!("UEFI quick update: {} changed sectors written; {} identical; {} total.\n",written,unchanged,sectors));
    Ok(())
}

/// Read-only. A file marker never enables the old BIOS raw-sector installer.
pub fn usb_file_installer_present() -> bool {
    Fat::open().and_then(|f| valid_source(&f).map(|_|())).is_ok()
}

/// Explicitly confirmed UEFI file-copy installer. Installs a complete, verified
/// bounded UEFI boot image (up to 64 MiB) stored as INSTALL.K8 on ordinary FAT32 USB sticks.
/// It never writes to USB or changes the BIOS installer implementation.
pub fn install_to_ahci() -> Result<(),FsError> {
    crate::setup_visual::start(1);
    let fat=Fat::open()?;
    let (payload,count)=valid_source(&fat)?;
    // The FAT32 USB medium can be readable while no AHCI SSD is present.
    // Refuse BEFORE expensive CRC reads; never write to an unknown disk.
    if !ahci::is_active() {
        crate::console::write_fmt(format_args!("UEFI install blocked: no AHCI SSD available.\n"));
        return Err(FsError::NoDisk);
    }
    if !storage::uefi_file_installer_unlock_ahci() {
        crate::console::write_fmt(format_args!("UEFI install blocked: AHCI safety gate failed.\n"));
        return Err(FsError::NoDisk);
    }
    // Safely distinguish an already installed SSD from a blank target.
    // A first-time installation still writes its complete boot partition.
    let mut existing_mbr=[0u8;SECTOR];
    let existing_installed=ahci::read_sector_stable(0,&mut existing_mbr)
        && &existing_mbr[432..440]==b"KOSHD82!"
        && existing_mbr[510]==0x55 && existing_mbr[511]==0xAA
        && (existing_mbr[450]==0x0C || existing_mbr[450]==0xEF);
    if existing_installed {
        let old_start=le32(&existing_mbr,454);
        let old_len=le32(&existing_mbr,458);
        let mut src_header=[0u8;SECTOR];
        fat.read_prefix(payload,&mut src_header)?;
        if old_start!=le32(&src_header,454) || old_len!=le32(&src_header,458) {
            crate::console::write_fmt(format_args!("UEFI quick update stopped: partition layout changed; preserving installed SSD.\n"));
            return Err(FsError::Io);
        }
    }
    if existing_installed {
        let index=block_index(&fat,count)?;
        // Return only after every changed block is verified and written.
        // The caller then checks KosmFS and finalizes the installed marker.
        return install_changed_blocks(&fat,payload,count,index);
    }
    // A first installation must still verify and install every boot sector.
    verify_boot_checksum(&fat,payload,count)?;
    let mut cursor=PayloadCursor::new(&fat,payload.first);
    let mut chunk=[0u8;2048];
    let mut checkpoint=[0u8;SECTOR];
    let mut checkpoint_lba=0u32;
    let mut written=0u32;
    let mut unchanged=0u32;
    // Read the source image header from its own FAT chain, independently of
    // the USB device MBR. The SSD is a separate AHCI device.
    crate::console::write_fmt(format_args!("UEFI file installer: copying {} boot sectors to AHCI SSD.\n",count));
    let mut offset=0u32;
    crate::setup_visual::start(0);
    while offset<count {
        let blocks=core::cmp::min(4,count-offset) as usize;
        cursor.read(&mut chunk[..blocks*SECTOR])?;
        for i in 0..blocks {
            let lba=offset+i as u32;
            let mut sec=[0u8;SECTOR];
            sec.copy_from_slice(&chunk[i*SECTOR..(i+1)*SECTOR]);
            if lba==0 && (&sec[432..440]!=MBR_TAG || &sec[416..420]!=b"K64B") {return Err(FsError::Io);}
            // Existing installations retain their installed marker and EFI
            // partition type until the update is fully checked and finalized.
            // The image header/version is finalized below, never as an
            // intermediate KOSUSB82 state on an already installed SSD.
            if existing_installed && lba==0 {
                unchanged+=1;
                continue;
            }
            if existing_installed {
                let mut current=[0u8;SECTOR];
                if !ahci::read_sector_stable(u64::from(lba),&mut current) {return Err(FsError::Io);}
                if current==sec {unchanged+=1;continue;}
            }
            if !ahci::write_sector_readback(u64::from(lba),&sec) {return Err(FsError::Io);}
            written+=1;
            checkpoint=sec;
            checkpoint_lba=lba;
            if written%128==0 {
                if !ahci::flush_cache() {return Err(FsError::Io);}
                let mut verify=[0u8;SECTOR];
                if !ahci::read_sector_stable(u64::from(checkpoint_lba),&mut verify)||verify!=checkpoint {return Err(FsError::Io);}
            }
        }
        offset+=blocks as u32;
        crate::setup_visual::progress(offset as u64,count as u64);

    }
    crate::setup_visual::stage(2);
    if !ahci::flush_cache(){return Err(FsError::Io);}
    if written>0 {
        let mut verify=[0u8;SECTOR];
        if !ahci::read_sector_stable(u64::from(checkpoint_lba),&mut verify)||verify!=checkpoint {return Err(FsError::Io);}
    }
    crate::console::write_fmt(format_args!("UEFI SSD: {} sectors written, {} identical sectors skipped.\n",written,unchanged));
    // Do not declare the SSD installed until the caller has also prepared
    // and verified KosmFS. The old USB marker is still present until finalize.
    Ok(())
}

/// Called only AFTER a successful payload copy and KosmFS preparation.
/// Converts source marker -> KOSHD82! in the SSD MBR and renames the SSD
/// FAT32 root marker KOSUSB82.TAG -> KOSHD82.TAG. The USB remains reusable.
pub fn finalize_installed_marker() -> Result<(),FsError> {
    let mut mbr=[0u8;SECTOR];
    if !ahci::read_sector_stable(0,&mut mbr)
        || (&mbr[432..440]!=MBR_TAG && &mbr[432..440]!=b"KOSHD82!")
        || mbr[510]!=0x55 || mbr[511]!=0xaa {return Err(FsError::Io);}
    let fat_start=2048u64;
    let mut bpb=[0u8;SECTOR];
    if !ahci::read_sector_stable(fat_start,&mut bpb) || le16(&bpb,11)!=512 {return Err(FsError::Io);}
    let spc=bpb[13] as u64;
    let reserved=le16(&bpb,14) as u64;
    let fats=bpb[16] as u64;
    let spf=le32(&bpb,36) as u64;
    let root=le32(&bpb,44) as u64;
    if spc==0 || spc>128 || root<2 || reserved==0 || fats==0 || spf==0 {return Err(FsError::Io);}
    let data=fat_start+reserved+fats*spf;
    let mut cluster=root;
    let mut renamed=false;
    // Root directory usually fits in its initial cluster. Traverse its FAT chain
    // in case another tool has inserted files before the marker.
    let max_steps=le32(&bpb,32) as u64/spc;
    for _ in 0..max_steps {
        let start=data+(cluster-2)*spc;
        for i in 0..spc {
            let lba=start+i;
            let mut sec=[0u8;SECTOR];
            if !ahci::read_sector_stable(lba,&mut sec) {return Err(FsError::Io);}
            for n in 0..16 {
                let pos=n*32;
                if sec[pos]==0 {break;}
                if &sec[pos..pos+11]==INSTALLED_FILE {
                    renamed=true;
                    break;
                }
                if &sec[pos..pos+11]!=TAG_FILE {continue;}
                let content_cluster=((le16(&sec,pos+20) as u64)<<16)|(le16(&sec,pos+26) as u64);
                if content_cluster<2 {return Err(FsError::Io);}
                let content_lba=data+(content_cluster-2)*spc;
                let mut content=[0u8;SECTOR];
                if !ahci::read_sector_stable(content_lba,&mut content) || &content[..8]!=FILE_TAG {return Err(FsError::Io);}
                content[..8].copy_from_slice(b"KOSHD82!");
                if !ahci::write_sector_verified(content_lba,&content) {return Err(FsError::Io);}
                sec[pos..pos+11].copy_from_slice(INSTALLED_FILE);
                if !ahci::write_sector_verified(lba,&sec) {return Err(FsError::Io);}
                renamed=true;break;
            }
            if renamed {break;}
        }
        if renamed {break;}
        let entry=cluster*4;
        let mut fs=[0u8;SECTOR];
        if !ahci::read_sector_stable(fat_start+reserved+entry/512,&mut fs) {return Err(FsError::Io);}
        let next=le32(&fs,(entry%512) as usize)&0x0fff_ffff;
        if next>=0x0fff_fff8 {break;}
        if next<2 || u64::from(next)==cluster {return Err(FsError::Io);}
        cluster=u64::from(next);
    }
    if !renamed {return Err(FsError::NotFound);}
    // USB uses 0x0C (regular FAT32-LBA) for Windows Explorer compatibility.
    // On the installed SSD, MBR type 0xEF identifies the FAT32 boot partition
    // as an EFI System Partition to firmware supporting MBR ESPs. This alone
    // does not create a firmware Boot#### entry; the user must boot in UEFI mode.
    if mbr[450] != 0x0C && mbr[450] != 0xEF {return Err(FsError::Io);}
    if le32(&mbr,454) != 2048 {return Err(FsError::Io);}
    mbr[450] = 0xEF;
    mbr[432..440].copy_from_slice(b"KOSHD82!");
    mbr[440..444].copy_from_slice(&crate::version::IMAGE_TAG.to_le_bytes());
    if !ahci::write_sector_verified(0,&mbr) || !ahci::flush_cache() {return Err(FsError::Io);}
    let mut check=[0u8;SECTOR];
    if !ahci::read_sector_stable(0,&mut check)
        || &check[432..440]!=b"KOSHD82!" || check[450]!=0xEF {return Err(FsError::Io);}
    Ok(())
}
