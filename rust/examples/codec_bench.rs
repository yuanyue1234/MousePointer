use mousepointer::cursor_codec::{is_ani_data, parse_ani, parse_cur_entries};
use std::{fs, hint::black_box, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let iterations: u64 = args
        .next()
        .ok_or("missing iteration count")?
        .to_str()
        .ok_or("invalid iteration count")?
        .parse()?;
    let inputs = args.map(fs::read).collect::<Result<Vec<_>, _>>()?;
    if iterations == 0 || inputs.is_empty() {
        return Err("supply an iteration count and cursor files".into());
    }
    let start = Instant::now();
    let mut count = 0usize;
    for _ in 0..iterations {
        for bytes in &inputs {
            let bytes = black_box(bytes);
            count += if is_ani_data(bytes) {
                black_box(parse_ani(bytes)?).frames.len()
            } else {
                black_box(parse_cur_entries(bytes)?).len()
            };
        }
    }
    println!("{} {}", start.elapsed().as_nanos(), count);
    Ok(())
}
