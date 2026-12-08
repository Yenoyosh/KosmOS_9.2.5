#![allow(dead_code)]

//! KosmOS XC executable format parser/permission helper.
//!
//! Format draft:
//!   KosmOS\XC // Rng(3) // DF // print hello // .setramvar(name,value)
//!   KosmOS\XC // Rng(2) // CR // NOP // HLT
//!
//! Rng levels:
//!   \  = unrestricted/full internal rights
//!   0  = kernel rights
//!   1  = system rights
//!   2  = recover rights
//!   3  = dev rights
//!   4  = user rights
//!
//! DF/FEF/DEF tokens are predefined KosmOS commands.
//! CR/CPU tokens are CPU opcodes and need recover/system/kernel/full rights.
//! `//` is the command separator.
//!
//! Phase-2 builtins implemented in shell.rs:
//!   .window(title), .size(w,h), .bg(color), .color(color), .text(x,y,text), .rect(x,y,w,h)
//!   .ramvar(name,value), .setramvar(name,value), .addram(name,value_or_var), .subram(name,value_or_var)
//!   .rndm(var,min,max) - KosmRandom inclusive random integer
//!   .fsread(path,var), .fswrite(path,value_or_var), .storageleft(var), .highscore(path,score_var,high_var)
//!   .sound(click|dialog|ok|bad|desktop|notify), .tone(hz,milliseconds)
//!   .snake_wrap(w,h), .snake_foodcheck(path), .boost(), .exit()
//!
//! Shell-only launcher:
//!   xc games/text.XC
//! If a .XC contains GUI/window/key/game opcodes, shell-only aborts cleanly.
//! Desktop-only launcher:
//!   gui xc games/snake.XC
//! Double-clicking a .XC file in the Desktop behaves like `run file.XC`.

pub const MAGIC: &str = "KosmOS\\XC";
pub const RNG_FULL: u8 = 255;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XcMode {
    Df,
    Cr,
}

pub fn parse_rng(token: &str) -> Option<u8> {
    let t = token.trim();
    let inner = if t.starts_with("Rng(") && t.ends_with(')') {
        &t[4..t.len() - 1]
    } else if t.starts_with("Rng<") && t.ends_with('>') {
        &t[4..t.len() - 1]
    } else {
        return None;
    };
    match inner.trim() {
        "\\" | "inf" | "INF" => Some(RNG_FULL),
        "0" => Some(0),
        "1" => Some(1),
        "2" => Some(2),
        "3" => Some(3),
        "4" => Some(4),
        _ => None,
    }
}

pub fn parse_mode(token: &str) -> Option<XcMode> {
    match token.trim() {
        "DF" | "FEF" | "DEF" => Some(XcMode::Df),
        "CR" | "CPU" => Some(XcMode::Cr),
        _ => None,
    }
}

pub fn rng_name(rng: u8) -> &'static str {
    match rng {
        RNG_FULL => "full/inf",
        0 => "kernel",
        1 => "system",
        2 => "recover",
        3 => "dev",
        4 => "user",
        _ => "unknown",
    }
}

pub fn df_allowed(rng: u8, cmd: &str) -> bool {
    let c = cmd.trim();
    match rng {
        RNG_FULL | 0 | 1 => true,
        // recover: can use normal shell/fs/run functionality, but no shutdown/profile/kill/perms escalation
        2 => !(c == "reboot"
            || c == "shutdown"
            || c == "shutdown multicore"
            || c.eq_ignore_ascii_case("shutdown PC/multicore")
            || c.starts_with("killprocess ")
            || c.starts_with("perms ")
            || c == "perms"
            || c.starts_with("enduserprofile")),
        // dev: safe dev commands, no intentional crashes/faults/power/profile/destructive kernel ops
        3 => !(c == "reboot"
            || c == "shutdown"
            || c == "shutdown multicore"
            || c.eq_ignore_ascii_case("shutdown PC/multicore")
            || c == "crash"
            || c == "bs"
            || c == "bluescreen"
            || c.starts_with("fault ")
            || c.starts_with("killprocess ")
            || c.starts_with("perms ")
            || c == "perms"
            || c.starts_with("enduserprofile")
            || c.starts_with("protecthardware ")),
        // user: even tighter, filesystem writes/deletes and hardware/protection changes are blocked
        4 => !(c == "reboot"
            || c == "shutdown"
            || c == "shutdown multicore"
            || c.eq_ignore_ascii_case("shutdown PC/multicore")
            || c == "crash"
            || c == "bs"
            || c == "bluescreen"
            || c.starts_with("fault ")
            || c.starts_with("killprocess ")
            || c.starts_with("perms ")
            || c == "perms"
            || c.starts_with("enduserprofile")
            || c.starts_with("protecthardware ")
            || c.starts_with("fs write ")
            || c.starts_with("fs delf ")
            || c.starts_with("fs delfol ")
            || c.starts_with("fs move ")
            || c.starts_with("fs rename ")
            || c.starts_with("fs copy ")),
        _ => false,
    }
}

pub fn cr_allowed(rng: u8, opcode: &str) -> bool {
    match rng {
        4 | 3 => false,
        2 => matches!(opcode.trim(), "NOP" | "HLT"),
        1 => matches!(opcode.trim(), "NOP" | "HLT" | "STI" | "CLI"),
        0 | RNG_FULL => matches!(opcode.trim(), "NOP" | "HLT" | "STI" | "CLI" | "INT3" | "UD2"),
        _ => false,
    }
}

pub fn is_event_token(token: &str) -> bool {
    let t = token.trim();
    t.starts_with("IP(") || t.starts_with("ky(") || t.contains(".pressed") || t.contains(".released")
}

pub fn function_name_and_args(token: &str) -> Option<(&str, &str)> {
    let t = token.trim();
    if !t.starts_with('.') || !t.ends_with(')') {
        return None;
    }
    let open = t.as_bytes().iter().position(|b| *b == b'(')?;
    if open < 1 {
        return None;
    }
    Some((&t[1..open], &t[open + 1..t.len() - 1]))
}
