// Built with 0.2.1 only. One complete EXT vertex payload spanning three
// compression blocks, including a partial final block.
use meshoptimizer_rs::codec::{encode_vertex_buffer, VertexEncoding};
use meshoptimizer_rs::{Error, Workspace};
use std::io::Write;

fn main() -> Result<(), Error> {
    let source: Vec<u8> = (0..513 * 4).map(|i| (i * 11 ^ (i >> 4)) as u8).collect();
    let payload = encode_vertex_buffer(
        &source,
        513,
        4,
        VertexEncoding::new(0, 2)?,
        &mut Workspace::default(),
    )?;
    std::io::stdout().write_all(&payload).unwrap();
    Ok(())
}
