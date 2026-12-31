// Compile this unchanged against both versions. Native runs emit the bytes
// for an independent comparison. The stripped wasm build retains the decode
// paths without linking stdout or the encoder.
use meshoptimizer_rs::codec::{BufferView, Filter, Mode};
use meshoptimizer_rs::{Error, Workspace};

fn decode() -> Result<Vec<u8>, Error> {
    let source = std::hint::black_box(include_bytes!("attributes.bin"));
    let view = BufferView::new(Mode::parse("ATTRIBUTES")?, Filter::parse("NONE")?, 513, 4)?;
    view.validate_parent(2052, Some(4))?;
    let mut ws = Workspace::default();
    let bytes = view.decode(source, &mut ws)?;
    let mut into = vec![0; view.byte_length()];
    view.decode_into(&mut into, source, &mut ws)?;
    if bytes != into {
        return Err(Error::InvalidStream);
    }
    Ok(bytes)
}

fn main() {
    #[cfg(target_arch = "wasm32")]
    let _ = std::hint::black_box(decode());
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::Write;
        std::io::stdout().write_all(&decode().unwrap()).unwrap();
    }
}
