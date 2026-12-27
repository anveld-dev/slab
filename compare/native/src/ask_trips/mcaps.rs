//! `trips-mcap`: everything in an MCAP, read with the `mcap` crate.
use super::Out;
use crate::ask_answers::{Res, say};
use mcap::{Channel, records::Record};
use std::collections::HashSet;

/// Each thing starts with a byte: 1 a channel, 2 a message, 3 an attachment, 4 a note, 5 a chunk.
pub fn write(path: &str, to: &str, every: u64) -> Res<()> {
    let file = std::fs::read(path).map_err(say(path))?;
    let mut out = Out::default();
    let (mut n, mut known) = (0u64, HashSet::new());
    for m in mcap::MessageStream::new(&file).map_err(say(path))? {
        let m = m.map_err(say(path))?;
        if known.insert(m.channel.id) { channel(&m.channel, &mut out); }
        n += 1;
        out.byte(2);
        out.count(m.channel.id as usize);
        out.count(m.sequence as usize);
        out.long(m.log_time);
        out.long(m.publish_time);
        out.sum(&m.data);
        out.bytes(if every > 0 && n % every == 0 { &m.data } else { &[] });
    }
    for r in mcap::read::LinearReader::new(&file).map_err(say(path))? {
        match r.map_err(say(path))? {
            Record::Attachment { header: h, data, .. } => {
                out.byte(3);
                out.long(h.log_time);
                out.long(h.create_time);
                out.text(&h.name);
                out.text(&h.media_type);
                out.long(data.len() as u64);
                out.sum(&data);
            }
            Record::Metadata(m) => { out.byte(4); out.text(&m.name); out.notes(m.metadata.iter()); }
            Record::Chunk { header, .. } => { out.byte(5); out.count(header.uncompressed_crc as usize); }
            _ => {}
        }
    }
    println!("{n} messages");
    std::fs::write(to, out.0).map_err(say(to))
}

fn channel(c: &Channel<'_>, out: &mut Out) {
    out.byte(1);
    out.count(c.id as usize);
    out.text(&c.topic);
    out.text(&c.message_encoding);
    out.notes(c.metadata.iter());
    out.byte(c.schema.is_some() as u8);
    if let Some(s) = &c.schema { out.text(&s.name); out.text(&s.encoding); out.bytes(&s.data); }
}
