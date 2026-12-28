use std::ffi::c_void;
use std::net::Ipv4Addr;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::IpHelper::{
    ICMP_ECHO_REPLY, IP_FLAG_DF, IP_OPTION_INFORMATION, IP_SUCCESS, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho2,
};

const LARGEST: usize = 9000;

/// Pings through Windows' own ICMP call, which needs no administrator rights.
pub struct Ping {
    handle: HANDLE,
    /// Aligned for the reply structure at its start; the echoed bytes and an ICMP error follow it.
    reply: Box<[u64]>,
}

impl Ping {
    pub fn new() -> Option<Self> {
        let handle = unsafe { IcmpCreateFile() }.ok()?;
        let room = size_of::<ICMP_ECHO_REPLY>() + LARGEST + 64;
        Some(Self { handle, reply: vec![0; room.div_ceil(8)].into() })
    }

    /// One ping of 32 bytes: milliseconds to the answer, or `None`. Windows counts whole ones, so
    /// under one is half of one.
    pub fn send(&mut self, target: Ipv4Addr, timeout_ms: u32) -> Option<f64> {
        self.echo(target, timeout_ms, 32, 128, false)
    }

    /// Whether a packet of `mtu` bytes gets there in one piece.
    pub fn fits(&mut self, target: Ipv4Addr, timeout_ms: u32, mtu: usize) -> bool {
        // 28 bytes of it are headers.
        self.echo(target, timeout_ms, mtu.saturating_sub(28), 64, true).is_some()
    }

    fn echo(&mut self, target: Ipv4Addr, timeout_ms: u32, size: usize, ttl: u8, whole: bool) -> Option<f64> {
        static DATA: [u8; LARGEST] = [0; LARGEST];
        let data = DATA.get(..size)?;
        let options =
            IP_OPTION_INFORMATION { Ttl: ttl, Flags: if whole { IP_FLAG_DF as u8 } else { 0 }, ..Default::default() };
        let reply: *mut c_void = self.reply.as_mut_ptr().cast();
        let replies = unsafe {
            IcmpSendEcho2(
                self.handle,
                None,
                None,
                None,
                u32::from_ne_bytes(target.octets()),
                data.as_ptr().cast(),
                size as u16,
                Some(&options),
                reply,
                size_of_val(&*self.reply) as u32,
                timeout_ms,
            )
        };
        if replies == 0 {
            return None;
        }
        let reply = unsafe { &*reply.cast::<ICMP_ECHO_REPLY>() };
        (reply.Status == IP_SUCCESS).then(|| f64::from(reply.RoundTripTime).max(0.5))
    }
}

impl Drop for Ping {
    fn drop(&mut self) {
        let _ = unsafe { IcmpCloseHandle(self.handle) };
    }
}
