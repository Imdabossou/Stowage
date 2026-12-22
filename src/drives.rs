//! Drives that are plugged in but not in use yet, and putting them in and out of use.

use std::collections::HashMap;
use std::path::PathBuf;
use zbus::zvariant::{OwnedObjectPath, Value};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Drive {
    pub name: String,
    /// The kernel's name for it, like `sdb1` or `dm-0`. The drive service goes by that one.
    pub device: String,
    pub mounted: Option<PathBuf>,
}

/// Partitions with files on them, from `lsblk`.
pub fn list() -> Vec<Drive> {
    let out = std::process::Command::new("lsblk").args(["-J", "-b", "-o", "KNAME,LABEL,SIZE,FSTYPE,MOUNTPOINTS,PARTTYPENAME"]).output();
    out.map(|o| parse(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

fn parse(json: &str) -> Vec<Drive> {
    #[derive(serde::Deserialize)]
    struct Block {
        kname: String,
        label: Option<String>,
        size: Option<u64>,
        fstype: Option<String>,
        #[serde(default)]
        mountpoints: Vec<Option<String>>,
        parttypename: Option<String>,
        #[serde(default)]
        children: Vec<Block>,
    }
    #[derive(serde::Deserialize)]
    struct All {
        blockdevices: Vec<Block>,
    }
    fn walk(b: Block, out: &mut Vec<Drive>) {
        const FILES: &[&str] =
            &["ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs", "vfat", "exfat", "ntfs", "ntfs3", "iso9660", "udf", "hfsplus", "apfs"];
        let files = b.fstype.as_deref().is_some_and(|f| FILES.contains(&f));
        // A volume that spans several disks is listed below each of them.
        let known = out.iter().any(|d| d.device == b.kname);
        if files && !known && !matches!(b.parttypename.as_deref(), Some("EFI System" | "Windows recovery environment")) {
            let name = b.label.filter(|l| !l.is_empty()).unwrap_or_else(|| format!("{} drive", crate::listing::fmt_size(b.size.unwrap_or(0))));
            out.push(Drive {
                name: crate::listing::display(name.as_ref()),
                device: b.kname,
                mounted: b.mountpoints.into_iter().flatten().find(|m| m.starts_with('/')).map(PathBuf::from),
            });
        }
        b.children.into_iter().for_each(|c| walk(c, out));
    }
    let mut out = vec![];
    if let Ok(all) = serde_json::from_str::<All>(json) {
        all.blockdevices.into_iter().for_each(|b| walk(b, &mut out));
    }
    out
}

/// Asks the system's drive service. It shows its own password box if one is needed.
fn call<R: serde::de::DeserializeOwned + zbus::zvariant::Type>(device: &str, method: &str) -> Result<R, String> {
    let path: String = device.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("_{b:02x}") }).collect();
    let path = OwnedObjectPath::try_from(format!("/org/freedesktop/UDisks2/block_devices/{path}")).map_err(|e| e.to_string())?;
    let bus = zbus::blocking::Connection::system().map_err(|e| e.to_string())?;
    let none: HashMap<&str, Value<'_>> = HashMap::new();
    let reply = bus.call_method(Some("org.freedesktop.UDisks2"), path, Some("org.freedesktop.UDisks2.Filesystem"), method, &none);
    match reply {
        Ok(m) => m.body().deserialize().map_err(|e| e.to_string()),
        Err(zbus::Error::MethodError(_, Some(text), _)) => Err(text),
        Err(e) => Err(e.to_string()),
    }
}

pub fn mount(device: &str) -> Result<PathBuf, String> {
    call::<String>(device, "Mount").map(PathBuf::from)
}

pub fn unmount(device: &str) -> Result<(), String> {
    call(device, "Unmount")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_partitions_with_files() {
        let v = parse(
            r#"{"blockdevices":[{"kname":"sda","label":null,"size":9,"fstype":null,"mountpoints":[null],"parttypename":null,"children":[
            {"kname":"sda1","label":null,"size":500000000,"fstype":"vfat","mountpoints":["/boot"],"parttypename":"EFI System"},
            {"kname":"sda2","label":"Root","size":9,"fstype":"ext4","mountpoints":["/"],"parttypename":"Linux filesystem"},
            {"kname":"sda3","label":null,"size":9,"fstype":"swap","mountpoints":["[SWAP]"],"parttypename":null}]},
            {"kname":"sdc","label":null,"size":9,"fstype":"linux_raid_member","mountpoints":[null],"parttypename":null,"children":[
            {"kname":"md0","label":"Pair","size":9,"fstype":"ext4","mountpoints":[null],"parttypename":null}]},
            {"kname":"sdd","label":null,"size":9,"fstype":"linux_raid_member","mountpoints":[null],"parttypename":null,"children":[
            {"kname":"md0","label":"Pair","size":9,"fstype":"ext4","mountpoints":[null],"parttypename":null}]},
            {"kname":"sdb1","label":"","size":64000000000,"fstype":"exfat","mountpoints":[null],"parttypename":null}]}"#,
        );
        let d = |n: &str, d: &str, m: Option<&str>| Drive { name: n.into(), device: d.into(), mounted: m.map(PathBuf::from) };
        assert_eq!(v, [d("Root", "sda2", Some("/")), d("Pair", "md0", None), d("64 GB drive", "sdb1", None)]);
    }
}
