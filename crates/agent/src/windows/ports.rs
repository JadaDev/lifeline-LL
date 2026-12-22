//! Which TCP ports are in use, read from Windows itself. Connecting to a port to test it would
//! miss services bound to one network card and fill the Remote Desktop log with noise.

use windows_sys::Win32::NetworkManagement::IpHelper::*;

fn table(family: u32) -> Option<Vec<u32>> {
    let mut size = 0u32;
    // The table can grow between asking for its size and reading it.
    for _ in 0..5 {
        let mut buf = vec![0u32; size as usize / 4 + 64];
        size = (buf.len() * 4) as u32;
        match unsafe { GetExtendedTcpTable(buf.as_mut_ptr() as *mut _, &mut size, 0, family, TCP_TABLE_OWNER_PID_LISTENER, 0) } {
            0 => return Some(buf),
            122 => continue,
            _ => return None,
        }
    }
    None
}

/// Every port something listens on, or None when Windows does not say.
pub fn listening() -> Option<Vec<u16>> {
    // The table starts with a row count. Rows are made of 32-bit fields, with the port in
    // network byte order: field 2 of 6 for IPv4, field 5 of 14 for IPv6.
    let read = |family, fields: usize, port: usize| -> Option<Vec<u16>> {
        let t = table(family)?;
        Some(t[1..].chunks_exact(fields).take(t[0] as usize).map(|r| u16::from_be(r[port] as u16)).collect())
    };
    let mut all = read(2, 6, 2)?;
    all.extend(read(23, 14, 5).unwrap_or_default());
    Some(all)
}

const _: () = assert!(std::mem::size_of::<MIB_TCPROW_OWNER_PID>() == 6 * 4 && std::mem::size_of::<MIB_TCP6ROW_OWNER_PID>() == 14 * 4);
const _: () = assert!(std::mem::offset_of!(MIB_TCPROW_OWNER_PID, dwLocalPort) == 2 * 4 && std::mem::offset_of!(MIB_TCP6ROW_OWNER_PID, dwLocalPort) == 5 * 4);

pub fn is_listening(port: u16) -> bool {
    match listening() {
        Some(l) => l.contains(&port),
        None => std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), std::time::Duration::from_millis(1500)).is_ok(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_port_is_seen_even_on_one_address() {
        for addr in ["127.0.0.5:0", "[::1]:0"] {
            let Ok(l) = std::net::TcpListener::bind(addr) else { continue };
            let port = l.local_addr().unwrap().port();
            assert!(super::listening().unwrap().contains(&port), "{addr}");
        }
    }
}
