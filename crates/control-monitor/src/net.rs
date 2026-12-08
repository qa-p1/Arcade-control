//! Per-app network (SPEC §4.3). Linux: TCP byte counters from `sock_diag`
//! (`tcp_info.bytes_acked/bytes_received`), mapped to processes through their
//! socket inodes: no privileges needed for the user's own apps, so no setcap
//! helper (see DECISIONS, "Decided by Claude"). macOS: `nettop`. Windows: not
//! available without the elevated ETW sampler (STATUS lists it as open).

use std::collections::HashMap;

pub trait NetCounter: Send {
    /// Bytes per second per pid since the last call; `None` when unavailable.
    fn sample(&mut self) -> Option<HashMap<u32, u64>>;
}

pub fn system() -> Box<dyn NetCounter> {
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::SockDiag::default())
    }
    #[cfg(target_os = "macos")]
    {
        Box::new(Nettop::default())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Box::new(Unavailable)
    }
}

pub struct Unavailable;

impl NetCounter for Unavailable {
    fn sample(&mut self) -> Option<HashMap<u32, u64>> {
        None
    }
}

/// Turns cumulative per-key totals into per-pid rates.
#[derive(Default)]
pub struct Rates {
    prev: HashMap<u64, u64>,
    at: Option<std::time::Instant>,
}

impl Rates {
    pub fn update(&mut self, totals: impl IntoIterator<Item = (u64, u32, u64)>) -> HashMap<u32, u64> {
        let now = std::time::Instant::now();
        let secs = self.at.map(|t| now.duration_since(t).as_secs_f64()).unwrap_or(0.0);
        let first = self.at.is_none();
        self.at = Some(now);
        let mut next = HashMap::new();
        let mut out: HashMap<u32, u64> = HashMap::new();
        for (key, pid, total) in totals {
            let delta = match self.prev.get(&key) {
                Some(p) => total.saturating_sub(*p),
                None if first => 0,
                None => total,
            };
            next.insert(key, total);
            if secs > 0.0 {
                *out.entry(pid).or_insert(0) += (delta as f64 / secs) as u64;
            }
        }
        self.prev = next;
        out
    }
}

/// `nettop -P -L 1 -x -J bytes_in,bytes_out` → (pid, total bytes).
pub fn parse_nettop(csv: &str) -> Vec<(u32, u64)> {
    csv.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            let pid = f.first()?.rsplit('.').next()?.parse().ok()?;
            let a: u64 = f.get(1)?.trim().parse().ok()?;
            let b: u64 = f.get(2)?.trim().parse().ok()?;
            Some((pid, a + b))
        })
        .collect()
}

#[derive(Default)]
pub struct Nettop(Rates);

impl NetCounter for Nettop {
    fn sample(&mut self) -> Option<HashMap<u32, u64>> {
        let o = arcade_link::process::command("nettop").args(["-P", "-L", "1", "-x", "-J", "bytes_in,bytes_out"]).output().ok()?;
        if !o.status.success() {
            return None;
        }
        Some(self.0.update(parse_nettop(&String::from_utf8_lossy(&o.stdout)).into_iter().map(|(p, t)| (p as u64, p, t))))
    }
}

#[cfg(target_os = "linux")]
pub mod linux {
    use super::*;

    const SOCK_DIAG_BY_FAMILY: u16 = 20;
    const INET_DIAG_INFO: u16 = 2;
    const NLMSG_DONE: u16 = 3;
    const NLMSG_ERROR: u16 = 2;

    #[derive(Default)]
    pub struct SockDiag {
        rates: Rates,
        broken: bool,
    }

    impl NetCounter for SockDiag {
        fn sample(&mut self) -> Option<HashMap<u32, u64>> {
            if self.broken {
                return None;
            }
            let mut sockets = Vec::new();
            for fam in [libc::AF_INET as u8, libc::AF_INET6 as u8] {
                match dump(fam) {
                    Some(v) => sockets.extend(v),
                    None => {
                        self.broken = true;
                        return None;
                    }
                }
            }
            let owners = inode_owners();
            Some(self.rates.update(sockets.into_iter().filter_map(|(ino, bytes)| owners.get(&ino).map(|pid| (ino as u64, *pid, bytes)))))
        }
    }

    /// socket inode → pid, for every process whose fds we can read.
    pub fn inode_owners() -> HashMap<u32, u32> {
        let mut m = HashMap::new();
        let Ok(rd) = std::fs::read_dir("/proc") else { return m };
        for e in rd.flatten() {
            let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
            let Ok(fds) = std::fs::read_dir(e.path().join("fd")) else { continue };
            for fd in fds.flatten() {
                if let Ok(t) = std::fs::read_link(fd.path()) {
                    let t = t.to_string_lossy();
                    if let Some(n) = t.strip_prefix("socket:[").and_then(|x| x.strip_suffix(']')).and_then(|x| x.parse().ok()) {
                        m.insert(n, pid);
                    }
                }
            }
        }
        m
    }

    /// One NETLINK_SOCK_DIAG dump of TCP sockets: (inode, bytes acked + received).
    fn dump(family: u8) -> Option<Vec<(u32, u64)>> {
        // SAFETY: plain socket syscalls on a buffer we own; the fd is closed on every path.
        unsafe {
            let fd = libc::socket(libc::AF_NETLINK, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, libc::NETLINK_SOCK_DIAG);
            if fd < 0 {
                return None;
            }
            let mut req = [0u8; 16 + 56];
            let len = req.len() as u32;
            req[0..4].copy_from_slice(&len.to_ne_bytes());
            req[4..6].copy_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
            req[6..8].copy_from_slice(&((libc::NLM_F_REQUEST | libc::NLM_F_DUMP) as u16).to_ne_bytes());
            req[16] = family;
            req[17] = libc::IPPROTO_TCP as u8;
            req[18] = 1 << (INET_DIAG_INFO - 1);
            req[20..24].copy_from_slice(&u32::MAX.to_ne_bytes());
            let mut sa: libc::sockaddr_nl = std::mem::zeroed();
            sa.nl_family = libc::AF_NETLINK as u16;
            if libc::sendto(fd, req.as_ptr().cast(), req.len(), 0, (&sa as *const libc::sockaddr_nl).cast(), std::mem::size_of::<libc::sockaddr_nl>() as u32)
                < 0
            {
                libc::close(fd);
                return None;
            }
            let mut out = Vec::new();
            let mut buf = vec![0u8; 64 * 1024];
            'recv: loop {
                let n = libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0);
                if n <= 0 {
                    libc::close(fd);
                    return if n == 0 { Some(out) } else { None };
                }
                let data = &buf[..n as usize];
                let mut off = 0;
                while off + 16 <= data.len() {
                    let mlen = u32::from_ne_bytes(data[off..off + 4].try_into().ok()?) as usize;
                    let mtype = u16::from_ne_bytes(data[off + 4..off + 6].try_into().ok()?);
                    if mlen < 16 || off + mlen > data.len() {
                        break;
                    }
                    match mtype {
                        NLMSG_DONE => break 'recv,
                        NLMSG_ERROR => {
                            libc::close(fd);
                            return None;
                        }
                        _ => {
                            if let Some(x) = parse_msg(&data[off + 16..off + mlen]) {
                                out.push(x);
                            }
                        }
                    }
                    off += (mlen + 3) & !3;
                }
            }
            libc::close(fd);
            Some(out)
        }
    }

    /// inet_diag_msg (72 bytes) then rtattrs; INET_DIAG_INFO holds tcp_info.
    pub fn parse_msg(m: &[u8]) -> Option<(u32, u64)> {
        if m.len() < 72 {
            return None;
        }
        let inode = u32::from_ne_bytes(m[68..72].try_into().ok()?);
        let mut off = 72;
        while off + 4 <= m.len() {
            let alen = u16::from_ne_bytes(m[off..off + 2].try_into().ok()?) as usize;
            let atype = u16::from_ne_bytes(m[off + 2..off + 4].try_into().ok()?);
            if alen < 4 || off + alen > m.len() {
                break;
            }
            if atype == INET_DIAG_INFO {
                let info = &m[off + 4..off + alen];
                // tcp_info: bytes_acked at 120, bytes_received at 128 (Linux ≥ 4.1).
                if info.len() >= 136 {
                    let acked = u64::from_ne_bytes(info[120..128].try_into().ok()?);
                    let recv = u64::from_ne_bytes(info[128..136].try_into().ok()?);
                    return Some((inode, acked + recv));
                }
            }
            off += (alen + 3) & !3;
        }
        None
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn counts_own_sockets() {
            // A real connection in this process: the dump must see its bytes.
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = l.local_addr().unwrap();
            let t = std::thread::spawn(move || {
                use std::io::Read;
                let (mut s, _) = l.accept().unwrap();
                let mut b = vec![0u8; 100_000];
                let mut got = 0;
                while got < 100_000 {
                    got += s.read(&mut b).unwrap();
                }
            });
            let mut c = std::net::TcpStream::connect(addr).unwrap();
            let mut d = SockDiag::default();
            assert!(d.sample().is_some(), "sock_diag available");
            std::io::Write::write_all(&mut c, &vec![7u8; 100_000]).unwrap();
            t.join().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(50));
            let r = d.sample().unwrap();
            assert!(r.get(&std::process::id()).copied().unwrap_or(0) > 0, "{r:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nettop_and_rates() {
        let csv = ",bytes_in,bytes_out,\nlaunchd.1,0,0,\nDiscord Helper.812,10240,2048,\n";
        assert_eq!(parse_nettop(csv), vec![(1, 0), (812, 12288)]);
        let mut r = Rates::default();
        assert!(r.update([(1, 812, 1000)]).values().all(|v| *v == 0), "first sample is a baseline");
        std::thread::sleep(std::time::Duration::from_millis(100));
        let x = r.update([(1, 812, 2000)]);
        // 1000 bytes over at least 100 ms (a busy runner sleeps longer): above zero, at most 10 000 B/s.
        assert!(x[&812] > 0 && x[&812] <= 10_000, "{x:?}");
    }
}
