// Synthetic compound-file builder copied from Dutchman core tests/solid_edge.rs.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
const CFB_END: u32 = 0xffff_fffe;
const CFB_FREE: u32 = 0xffff_ffff;
const CFB_FAT: u32 = 0xffff_fffd;

/// Root storage classes of the three document kinds, as the little-endian GUID bytes.
pub const PART_CLASS: [u8; 16] = guid(
    0x23c5_2e80,
    0x4698,
    0x11ce,
    [0xb3, 0x07, 0x08, 0x00, 0x36, 0x3a, 0x1e, 0x02],
);
const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> [u8; 16] {
    let a = data1.to_le_bytes();
    let b = data2.to_le_bytes();
    let c = data3.to_le_bytes();
    [
        a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], data4[0], data4[1], data4[2], data4[3],
        data4[4], data4[5], data4[6], data4[7],
    ]
}

fn put_u16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn name(entry: &mut [u8], value: &str) {
    for (i, unit) in value.encode_utf16().enumerate() {
        put_u16(entry, i * 2, unit);
    }
    put_u16(entry, 64, u16::try_from((value.len() + 1) * 2).unwrap());
}

fn entry(
    directory: &mut [u8],
    index: usize,
    value: &str,
    kind: u8,
    child: u32,
    sector: Option<usize>,
) {
    let bytes = &mut directory[index * 128..(index + 1) * 128];
    name(bytes, value);
    bytes[66] = kind;
    bytes[67] = 1;
    put_u32(bytes, 76, child);
    put_u32(
        bytes,
        116,
        sector.map_or(CFB_END, |value| u32::try_from(value).unwrap()),
    );
    bytes[120..128].copy_from_slice(&(if sector.is_some() { 4096u64 } else { 0 }).to_le_bytes());
}

/// An empty partition using the cube builder's header and end marker.
pub fn empty_partition() -> Vec<u8> {
    let description = b": TRANSMIT FILE (partition)";
    let schema = b"SCH_999_13006";
    let mut bytes = b"PS".to_vec();
    bytes.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(description);
    bytes.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(schema);
    bytes.extend_from_slice(&0u32.to_be_bytes());
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

/// A compound file whose root has the given class and holds `PSMroots` and `JSitesList`,
/// followed by one `.P_B` stream for each partition.
pub fn document(class: [u8; 16], partitions: &[Vec<u8>]) -> Vec<u8> {
    // Two directory sectors hold the root, three named entries and up to four streams.
    assert!(partitions.len() <= 4);
    let fat = 2 + 8 * partitions.len();
    let mut file = vec![0u8; (fat + 2) * 512];
    file[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    put_u16(&mut file, 24, 0x003e);
    put_u16(&mut file, 26, 3);
    put_u16(&mut file, 28, 0xfffe);
    put_u16(&mut file, 30, 9);
    put_u16(&mut file, 32, 6);
    put_u32(&mut file, 44, 1);
    put_u32(&mut file, 48, 0);
    put_u32(&mut file, 56, 4096);
    put_u32(&mut file, 60, CFB_END);
    put_u32(&mut file, 68, CFB_END);
    for index in 0..109 {
        put_u32(&mut file, 76 + index * 4, CFB_FREE);
    }
    put_u32(&mut file, 76, u32::try_from(fat).unwrap());
    let directory = &mut file[512..1536];
    for slot in directory.as_chunks_mut::<128>().0 {
        slot[68..80].fill(0xff);
    }
    entry(directory, 0, "Root Entry", 5, 3, None);
    directory[80..96].copy_from_slice(&class);
    entry(directory, 1, "PSMroots", 2, u32::MAX, None);
    entry(directory, 2, "JSitesList", 2, u32::MAX, None);
    // CFB orders names by UTF-16 length, then uppercase spelling. All three
    // root children are black, with PARASOLID between PSMroots and JSitesList.
    entry(directory, 3, "PARASOLID", 1, CFB_FREE, None);
    put_u32(directory, 384 + 68, 1);
    put_u32(directory, 384 + 72, 2);
    for (index, stream) in partitions.iter().enumerate() {
        assert!(stream.len() <= 4096);
        let slot = 4 + index;
        entry(
            directory,
            slot,
            &format!("STREAM{index}.P_B"),
            2,
            u32::MAX,
            Some(2 + 8 * index),
        );
    }
    // STREAM0.P_B through STREAM3.P_B are already in CFB name order. An empty
    // storage must have NO_STREAM as its child, never a pointer to a free slot.
    let slots: Vec<usize> = (4..4 + partitions.len()).collect();
    let red_depth = if slots.is_empty() {
        0
    } else {
        slots.len().ilog2()
    };
    let child = sibling_tree(directory, &slots, 0, red_depth);
    put_u32(directory, 384 + 76, child);
    for (index, stream) in partitions.iter().enumerate() {
        let start = (3 + 8 * index) * 512;
        file[start..start + stream.len()].copy_from_slice(stream);
    }
    let table = &mut file[(fat + 1) * 512..(fat + 2) * 512];
    table.fill(0xff);
    put_u32(table, 0, 1);
    put_u32(table, 4, CFB_END);
    for index in 0..partitions.len() {
        for sector in 2 + index * 8..10 + index * 8 {
            let next = if sector == 9 + index * 8 {
                CFB_END
            } else {
                u32::try_from(sector + 1).unwrap()
            };
            put_u32(table, sector * 4, next);
        }
    }
    put_u32(table, fat * 4, CFB_FAT);
    file
}

/// Build a balanced sibling tree, coloring its deepest leaves red so every
/// path to a missing child has the same black height.
fn sibling_tree(directory: &mut [u8], slots: &[usize], depth: u32, red_depth: u32) -> u32 {
    if slots.is_empty() {
        return CFB_FREE;
    }
    let middle = slots.len() / 2;
    let slot = slots[middle];
    let left = sibling_tree(directory, &slots[..middle], depth + 1, red_depth);
    let right = sibling_tree(directory, &slots[middle + 1..], depth + 1, red_depth);
    directory[slot * 128 + 67] = u8::from(depth == 0 || depth != red_depth);
    put_u32(directory, slot * 128 + 68, left);
    put_u32(directory, slot * 128 + 72, right);
    u32::try_from(slot).unwrap()
}
