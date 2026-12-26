//! Looks whether both rooms hold: ours, which Mailroom made with bwrap, and
//! the one that WebKit made in it for the process that draws. WebKit goes on
//! without its room when it can't make one, and only writes a line about it.
use std::fs;

pub fn check() -> Result<(), String> {
    // Our room has no way to the network but to itself.
    let ways = fs::read_dir("/sys/class/net").map_err(|e| format!("the network can't be looked at: {e}"))?;
    let net = fs::read_to_string("/proc/self/net/dev").map_err(|e| format!("the network can't be looked at: {e}"))?;
    drop(ways);
    if let Some(way) = net.lines().skip(2).filter_map(|l| l.split(':').next()).map(str::trim).find(|w| *w != "lo") {
        return Err(format!("the page process has a network: {way}"));
    }
    let mut drawing = 0;
    for entry in fs::read_dir("/proc").map_err(|e| e.to_string())?.flatten() {
        let path = entry.path();
        if fs::read_to_string(path.join("comm")).is_ok_and(|c| c.trim() == "WPEWebProcess") {
            for room in ["mnt", "pid", "net"] {
                let theirs = fs::read_link(path.join("ns").join(room)).map_err(|e| format!("its room can't be looked at: {e}"))?;
                let ours = fs::read_link(format!("/proc/self/ns/{room}")).map_err(|e| e.to_string())?;
                if theirs == ours {
                    return Err(format!("the process that draws has no room of its own ({room})"));
                }
            }
            drawing += 1;
        }
    }
    if drawing == 0 { Err("the process that draws can't be found".into()) } else { Ok(()) }
}
