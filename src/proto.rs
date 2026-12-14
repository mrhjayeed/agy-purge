use crate::safety::contains_bytes_path_boundary;
use anyhow::{bail, Context, Result};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// A single decoded top-level protobuf wire field with its exact original byte slice `[start..end]`.
#[derive(Debug, Clone)]
struct WireField<'a> {
    field_num: u32,
    wire_type: u8,
    raw: &'a [u8],
    payload: &'a [u8],
}

fn read_varint(buf: &[u8], pos: &mut usize) -> Result<u64> {
    let mut val = 0u64;
    let mut shift = 0u32;
    while *pos < buf.len() {
        let b = buf[*pos];
        *pos += 1;
        if shift >= 64 {
            bail!("Malformed protobuf varint (overflow)");
        }
        val |= u64::from(b & 0x7f) << shift;
        if (b & 0x80) == 0 {
            return Ok(val);
        }
        shift += 7;
    }
    bail!("Unexpected EOF while reading protobuf varint");
}

fn decode_fields(buf: &[u8]) -> Result<Vec<WireField<'_>>> {
    let mut pos = 0usize;
    let mut out = Vec::new();
    while pos < buf.len() {
        let start = pos;
        let tag = read_varint(buf, &mut pos)?;
        let field_num = (tag >> 3) as u32;
        let wire_type = (tag & 0x07) as u8;
        let payload = match wire_type {
            0 => {
                let p_start = pos;
                let _ = read_varint(buf, &mut pos)?;
                &buf[p_start..pos]
            }
            1 => {
                if pos + 8 > buf.len() {
                    bail!("Unexpected EOF in 64-bit protobuf field");
                }
                let slice = &buf[pos..pos + 8];
                pos += 8;
                slice
            }
            2 => {
                let len = read_varint(buf, &mut pos)? as usize;
                let end = pos
                    .checked_add(len)
                    .filter(|&e| e <= buf.len())
                    .context("Unexpected EOF in length-delimited protobuf field")?;
                let slice = &buf[pos..end];
                pos = end;
                slice
            }
            5 => {
                if pos + 4 > buf.len() {
                    bail!("Unexpected EOF in 32-bit protobuf field");
                }
                let slice = &buf[pos..pos + 4];
                pos += 4;
                slice
            }
            other => bail!("Unsupported protobuf wire type: {other}"),
        };
        out.push(WireField {
            field_num,
            wire_type,
            raw: &buf[start..pos],
            payload,
        });
    }
    Ok(out)
}

/// Extract the string key (field 1, wire type 2) from a protobuf map entry payload.
fn extract_map_entry_key(entry_payload: &[u8]) -> Option<&str> {
    let sub = decode_fields(entry_payload).ok()?;
    for f in sub {
        if f.field_num == 1 && f.wire_type == 2 {
            return std::str::from_utf8(f.payload).ok();
        }
    }
    None
}

fn entry_matches(
    field: &WireField<'_>,
    matched_ids: &BTreeSet<String>,
    other_workspace_ids: &BTreeSet<String>,
    path_bytes: &[u8],
    uri_bytes: &[u8],
) -> bool {
    if field.wire_type != 2 {
        return false;
    }

    if let Some(key) = extract_map_entry_key(field.payload) {
        if matched_ids.contains(key) {
            return true;
        }
        if other_workspace_ids.contains(key) {
            return false;
        }
    }

    contains_bytes_path_boundary(field.payload, path_bytes)
        || contains_bytes_path_boundary(field.payload, uri_bytes)
}

/// Count how many map entries in `agyhub_summaries_proto.pb` belong to the target project.
pub fn count_matching_entries(
    proto_path: &Path,
    matched_ids: &BTreeSet<String>,
    other_workspace_ids: &BTreeSet<String>,
    target_path: &str,
    target_uri: &str,
) -> Result<usize> {
    if !proto_path.is_file() {
        return Ok(0);
    }
    let data =
        fs::read(proto_path).with_context(|| format!("Failed to read {}", proto_path.display()))?;
    if data.is_empty() {
        return Ok(0);
    }

    let fields = decode_fields(&data)
        .with_context(|| format!("Failed to parse protobuf {}", proto_path.display()))?;
    let path_bytes = target_path.as_bytes();
    let uri_bytes = target_uri.as_bytes();

    let count = fields
        .iter()
        .filter(|f| entry_matches(f, matched_ids, other_workspace_ids, path_bytes, uri_bytes))
        .count();
    Ok(count)
}

/// Surgically remove matching map entries from `agyhub_summaries_proto.pb` while preserving
/// every surviving entry's exact original bytes, and replace the file atomically.
pub fn prune_entries(
    proto_path: &Path,
    matched_ids: &BTreeSet<String>,
    other_workspace_ids: &BTreeSet<String>,
    target_path: &str,
    target_uri: &str,
) -> Result<usize> {
    if !proto_path.is_file() {
        return Ok(0);
    }
    let orig_meta = fs::metadata(proto_path)?;
    let data =
        fs::read(proto_path).with_context(|| format!("Failed to read {}", proto_path.display()))?;
    if data.is_empty() {
        return Ok(0);
    }

    let fields = decode_fields(&data)
        .with_context(|| format!("Failed to parse protobuf {}", proto_path.display()))?;
    let path_bytes = target_path.as_bytes();
    let uri_bytes = target_uri.as_bytes();

    let mut out = Vec::with_capacity(data.len());
    let mut removed = 0usize;

    for f in &fields {
        if entry_matches(f, matched_ids, other_workspace_ids, path_bytes, uri_bytes) {
            removed += 1;
        } else {
            out.extend_from_slice(f.raw);
        }
    }

    if removed == 0 {
        return Ok(0);
    }

    let tmp_name = format!(
        ".{}.agy-purge.tmp.{}",
        proto_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("proto"),
        std::process::id()
    );
    let tmp_path = proto_path
        .parent()
        .unwrap_or_else(|| Path::new("/tmp"))
        .join(tmp_name);

    fs::write(&tmp_path, &out)
        .with_context(|| format!("Failed to write temp protobuf {}", tmp_path.display()))?;
    let _ = fs::set_permissions(&tmp_path, orig_meta.permissions());
    fs::rename(&tmp_path, proto_path).with_context(|| {
        let _ = fs::remove_file(&tmp_path);
        format!("Failed to replace {}", proto_path.display())
    })?;

    Ok(removed)
}

#[cfg(test)]
pub(crate) fn encode_test_map_entry(uuid: &str, value_payload: &[u8]) -> Vec<u8> {
    fn write_varint(buf: &mut Vec<u8>, mut v: u64) {
        loop {
            let byte = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                buf.push(byte);
                break;
            } else {
                buf.push(byte | 0x80);
            }
        }
    }

    let mut entry = Vec::new();
    // field 1 (key): tag = (1 << 3) | 2 = 0x0a
    entry.push(0x0a);
    write_varint(&mut entry, uuid.len() as u64);
    entry.extend_from_slice(uuid.as_bytes());
    // field 2 (value): tag = (2 << 3) | 2 = 0x12
    entry.push(0x12);
    write_varint(&mut entry, value_payload.len() as u64);
    entry.extend_from_slice(value_payload);

    let mut outer = Vec::new();
    outer.push(0x0a);
    write_varint(&mut outer, entry.len() as u64);
    outer.extend_from_slice(&entry);
    outer
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn prunes_only_matching_map_entries_and_preserves_others_byte_for_byte() {
        let dir = TempDir::new().unwrap();
        let pb = dir.path().join("agyhub_summaries_proto.pb");

        let e_target = encode_test_map_entry(
            "uuid-target",
            b"\x0a\x22/home/user/projects/acme-prototype\x12\x05hello",
        );
        let e_other_mentions = encode_test_map_entry(
            "uuid-other",
            b"\x0a\x22/home/user/projects/acme-prototype\x12\x09mentioned",
        );
        let e_unrelated = encode_test_map_entry(
            "uuid-unrelated",
            b"\x0a\x1f/home/user/projects/unrelated\x12\x02ok",
        );

        let mut combined = Vec::new();
        combined.extend_from_slice(&e_target);
        combined.extend_from_slice(&e_other_mentions);
        combined.extend_from_slice(&e_unrelated);
        fs::write(&pb, &combined).unwrap();

        let matched = BTreeSet::from(["uuid-target".to_string()]);
        let others = BTreeSet::from(["uuid-other".to_string()]);

        assert_eq!(
            count_matching_entries(
                &pb,
                &matched,
                &others,
                "/home/user/projects/acme-prototype",
                "file:///home/user/projects/acme-prototype",
            )
            .unwrap(),
            1
        );

        let removed = prune_entries(
            &pb,
            &matched,
            &others,
            "/home/user/projects/acme-prototype",
            "file:///home/user/projects/acme-prototype",
        )
        .unwrap();
        assert_eq!(removed, 1);

        let mut expected = Vec::new();
        expected.extend_from_slice(&e_other_mentions);
        expected.extend_from_slice(&e_unrelated);
        assert_eq!(fs::read(&pb).unwrap(), expected);

        assert_eq!(
            count_matching_entries(
                &pb,
                &matched,
                &others,
                "/home/user/projects/acme-prototype",
                "file:///home/user/projects/acme-prototype",
            )
            .unwrap(),
            0
        );
    }
}
