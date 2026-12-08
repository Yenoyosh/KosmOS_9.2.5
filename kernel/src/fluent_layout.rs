//! Pure, allocation-free FluentWave geometry and preference format.
//! This file can be tested independently: rustc --test fluent_layout.rs.
#![allow(dead_code)]

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect { pub x: usize, pub y: usize, pub w: usize, pub h: usize }
impl Rect {
    pub const EMPTY: Self = Self { x: 0, y: 0, w: 0, h: 0 };
    pub const fn new(x: usize, y: usize, w: usize, h: usize) -> Self { Self { x, y, w, h } }
    pub fn right(self) -> usize { self.x.saturating_add(self.w) }
    pub fn bottom(self) -> usize { self.y.saturating_add(self.h) }
    pub fn area(self) -> usize { self.w.saturating_mul(self.h) }
    pub fn contains(self, x: usize, y: usize) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn intersects(self, b: Self) -> bool {
        self.w > 0 && self.h > 0 && b.w > 0 && b.h > 0 && self.x < b.right()
            && self.right() > b.x && self.y < b.bottom() && self.bottom() > b.y
    }
    pub fn intersect(self, b: Self) -> Self {
        let x=self.x.max(b.x); let y=self.y.max(b.y);
        Self::new(x,y,self.right().min(b.right()).saturating_sub(x),self.bottom().min(b.bottom()).saturating_sub(y))
    }
    pub fn union(self, b: Self) -> Self {
        if self.area()==0 { return b; } if b.area()==0 { return self; }
        let x=self.x.min(b.x); let y=self.y.min(b.y);
        Self::new(x,y,self.right().max(b.right()).saturating_sub(x),self.bottom().max(b.bottom()).saturating_sub(y))
    }
    pub fn inset(self, n: usize) -> Self {
        let dx=n.min(self.w/2); let dy=n.min(self.h/2);
        Self::new(self.x+dx,self.y+dy,self.w.saturating_sub(2*dx),self.h.saturating_sub(2*dy))
    }
    pub fn expand(self, n: usize) -> Self {
        if self.area()==0 {return self;}
        let x=self.x.saturating_sub(n); let y=self.y.saturating_sub(n);
        Self::new(x,y,self.right().saturating_add(n).saturating_sub(x),self.bottom().saturating_add(n).saturating_sub(y))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Damage { pub rects: [Rect; 16], pub len: usize }
impl Damage {
    pub const fn new() -> Self { Self { rects: [Rect::EMPTY;16], len: 0 } }
    pub fn add(&mut self, mut rect: Rect) {
        if rect.area()==0 { return; }
        // Merge intersections, but do not turn distant hover targets into a
        // full-screen stripe. Restart after each merge for transitive overlaps.
        let mut i=0;
        while i<self.len {
            let old=self.rects[i]; let joined=old.union(rect);
            if old.intersects(rect) && joined.area() <= old.area().saturating_add(rect.area()).saturating_add(512) {
                rect=joined; self.len-=1; self.rects[i]=self.rects[self.len]; i=0;
            } else { i+=1; }
        }
        if self.len<self.rects.len() { self.rects[self.len]=rect; self.len+=1; }
        else {
            let mut best=0; let mut growth=usize::MAX;
            for i in 0..self.len {
                let g=self.rects[i].union(rect).area().saturating_sub(self.rects[i].area());
                if g<growth { best=i; growth=g; }
            }
            self.rects[best]=self.rects[best].union(rect);
        }
    }
    pub fn take(&mut self) -> Self { let out=*self; *self=Self::new(); out }
}

pub const TASKBAR_MAX_SLOTS: usize = 12;
#[derive(Clone, Copy, Debug)]
pub struct TaskbarLayout {
    pub bar: Rect, pub clock: Rect, pub battery: Rect, pub network: Rect, pub sound: Rect,
    pub icons: [Rect; TASKBAR_MAX_SLOTS], pub count: usize, pub overflow: Rect,
}
pub fn taskbar_layout(width: usize, height: usize, requested: usize, battery: bool, compact: bool) -> TaskbarLayout {
    let bar_h=(if compact { 40usize } else { 48usize }).min(height);
    let bar=Rect::new(0,height.saturating_sub(bar_h),width,bar_h);
    let clock_w=96usize.min(width.saturating_sub(8));
    let clock=Rect::new(width.saturating_sub(clock_w+12),bar.y+4,clock_w,bar_h.saturating_sub(8));
    let bat_w=if battery && width>=560 { 62 } else { 0 };
    let bat=Rect::new(clock.x.saturating_sub(bat_w+8),bar.y+4,bat_w,bar_h.saturating_sub(8));
    // Reserve permanent LAN + sound controls before dynamically sized app slots.
    let right=if bat_w>0 { bat.x } else { clock.x };
    let sound=Rect::new(right.saturating_sub(42),bar.y+4,34,bar_h.saturating_sub(8));
    let network=Rect::new(sound.x.saturating_sub(42),bar.y+4,34,bar_h.saturating_sub(8));
    let icons_end=network.x.saturating_sub(8);
    let available=icons_end.saturating_sub(12);
    let requested=requested.min(TASKBAR_MAX_SLOTS);
    let step=if requested>0 { (available/requested).clamp(28,44) } else { 44 };
    let capacity=(available/step).min(TASKBAR_MAX_SLOTS);
    let overflow_needed=requested>capacity && capacity>0;
    let count=if overflow_needed { capacity.saturating_sub(1) } else { requested.min(capacity) };
    let mut icons=[Rect::EMPTY;TASKBAR_MAX_SLOTS];
    let button_h=bar_h.saturating_sub(8);
    for i in 0..count { icons[i]=Rect::new(12+i*step,bar.y+4,step.saturating_sub(4),button_h); }
    let overflow=if overflow_needed { Rect::new(12+count*step,bar.y+4,step.saturating_sub(4),button_h) } else { Rect::EMPTY };
    TaskbarLayout { bar,clock,battery:bat,network,sound,icons,count,overflow }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preferences {
    pub dark: bool, pub accent: bool, pub motion: bool, pub show_date: bool,
    pub desktop_icons: bool, pub primary_right: bool, pub compact_bar: bool, pub snap: bool,
}
impl Preferences {
    pub const DEFAULT: Self = Self { dark:false,accent:true,motion:true,show_date:true,desktop_icons:true,primary_right:false,compact_bar:true,snap:true };
    pub fn encode(self) -> [u8;16] {
        // A versioned binary record with checksum. Unknown/corrupt settings
        // are rejected as a whole, not partially applied.
        let mut b=[0u8;16]; b[..4].copy_from_slice(b"FW76"); b[4]=1;
        b[5]=self.dark as u8; b[6]=self.accent as u8; b[7]=self.motion as u8;
        b[8]=self.show_date as u8; b[9]=self.desktop_icons as u8;
        b[10]=self.primary_right as u8; b[11]=self.compact_bar as u8; b[12]=self.snap as u8;
        b[15]=b[..15].iter().fold(0xA5u8,|a,v|a^v); b
    }
    pub fn decode(b: &[u8]) -> Option<Self> {
        if b.len()!=16 || &b[..4]!=b"FW76" || b[4]!=1 || b[5..13].iter().any(|v|*v>1)
            || b[15]!=b[..15].iter().fold(0xA5u8,|a,v|a^v) { return None; }
        Some(Self {dark:b[5]!=0,accent:b[6]!=0,motion:b[7]!=0,show_date:b[8]!=0,
            desktop_icons:b[9]!=0,primary_right:b[10]!=0,compact_bar:b[11]!=0,snap:b[12]!=0})
    }
}

#[derive(Clone,Copy,Debug)]
pub struct SettingsLayout { pub sidebar: Rect, pub main: Rect, pub nav: [Rect;8], pub rows: [Rect;6], pub visible_rows: usize }
pub fn settings_layout(body: Rect) -> SettingsLayout {
    let sidebar_w=(if body.w>=560 { 156usize } else { 120usize }).min(body.w/3);
    let sidebar=Rect::new(body.x,body.y,sidebar_w,body.h);
    let main=Rect::new(body.x+sidebar_w+16,body.y,body.w.saturating_sub(sidebar_w+32),body.h);
    let nav_h=34usize.min(body.h.saturating_sub(44)/8).max(20);
    let mut nav=[Rect::EMPTY;8];
    for i in 0..8 { nav[i]=Rect::new(sidebar.x+8,sidebar.y+40+i*nav_h,sidebar.w.saturating_sub(16),nav_h.saturating_sub(2)).intersect(sidebar); }
    let mut rows=[Rect::EMPTY;6];
    let visible_rows=(main.h.saturating_sub(82)/56).min(rows.len());
    for i in 0..visible_rows { rows[i]=Rect::new(main.x,main.y+62+i*56,main.w,48); }
    SettingsLayout {sidebar,main,nav,rows,visible_rows}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn right_and_bottom_are_exclusive() { let r=Rect::new(2,3,5,7); assert!(r.contains(6,9)); assert!(!r.contains(7,9)); assert!(!r.contains(6,10)); }
    #[test] fn taskbar_does_not_overlap_clock() {
        for w in [320,480,640,800,1024,1280,1920,2560] { for count in 0..=12 { for battery in [false,true] { for compact in [false,true] {
            let t=taskbar_layout(w,720,count,battery,compact);
            for r in t.icons[..t.count].iter().chain([t.overflow].iter()) {
                assert!(!r.intersects(t.clock)); assert!(!r.intersects(t.battery)); assert!(r.right()<=w); assert!(r.bottom()<=720);
            }
            assert_eq!(t.bar.bottom(),720); assert!(t.clock.w>=80);
        }}}}
    }
    #[test] fn prefs_round_trip_and_corruption() { let p=Preferences::DEFAULT; assert_eq!(Preferences::decode(&p.encode()),Some(p)); let mut b=p.encode(); b[8]=2; assert!(Preferences::decode(&b).is_none()); }
    #[test] fn damage_covers_inputs() { let mut d=Damage::new(); for i in 0..30 { d.add(Rect::new(i*9,i*3,16,16)); } assert!(d.len<=16); for i in 0..30 { assert!(d.rects[..d.len].iter().any(|r|r.contains(i*9+8,i*3+8))); } }
    #[test] fn settings_never_overlaps_navigation() { for w in [420,560,640,900] {let s=settings_layout(Rect::new(20,50,w,390)); for r in &s.rows[..s.visible_rows] {assert!(!r.intersects(s.sidebar));assert!(r.right()<=20+w);}} }
}
