//! Mede o custo de amostrar o gerador Bedrock do Basalt (ADR 0006, tarefa 5).
//!
//! Uso: `worldgen-probe <seed> <data/1.26.70> [size]`
//! Emite um JSON com tempo por amostra, hashes dos resultados e pico de memória.

use std::collections::hash_map::DefaultHasher;
use std::env;
use std::error::Error;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::time::Instant;

use basalt_worldgen::generator::Generator;

fn peak_memory_mb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024)
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args().skip(1);
    let seed: i64 = args
        .next()
        .ok_or("faltou a seed")?
        .parse()
        .map_err(|_| "seed inválida")?;
    let data = args.next().ok_or("faltou o diretório de dados")?;
    let size: i32 = args.next().unwrap_or_else(|| "256".to_string()).parse()?;
    if size <= 0 || size > 2048 {
        return Err("size precisa ficar entre 1 e 2048".into());
    }

    let load_start = Instant::now();
    let generator = Generator::new(seed, Path::new(&data))?;
    let load_ms = load_start.elapsed().as_secs_f64() * 1000.0;

    let mut height_hash = DefaultHasher::new();
    let mut height_sum: i64 = 0;
    let start = Instant::now();
    for z in 0..size {
        for x in 0..size {
            let height = generator.surface_at(x, z);
            height_sum += i64::from(height);
            (x, z, height).hash(&mut height_hash);
        }
    }
    let size_u64 = u64::try_from(size).map_err(|_| "size precisa ser positivo")?;
    let surfaces = size_u64 * size_u64;
    let surface_ms = start.elapsed().as_secs_f64() * 1000.0;

    let mut biome_hash = DefaultHasher::new();
    let start = Instant::now();
    for z in 0..size {
        for x in 0..size {
            let biome = generator.biome_at(x, 64, z);
            (x, z, biome).hash(&mut biome_hash);
        }
    }
    let biome_ms = start.elapsed().as_secs_f64() * 1000.0;

    let memory = peak_memory_mb();
    println!(
        concat!(
            "{{\"seed\":{seed},\"size\":{size},\"samples\":{samples},",
            "\"load_ms\":{load_ms:.1},",
            "\"surface_ms\":{surface_ms:.1},\"surface_us_per_sample\":{surface_us:.3},",
            "\"surface_height_sum\":{height_sum},\"surface_hash\":{height_hash},",
            "\"biome_ms\":{biome_ms:.1},\"biome_us_per_sample\":{biome_us:.3},",
            "\"biome_hash\":{biome_hash},",
            "\"peak_memory_mb\":{memory}}}"
        ),
        seed = seed,
        size = size,
        samples = surfaces,
        load_ms = load_ms,
        surface_ms = surface_ms,
        surface_us = surface_ms * 1000.0 / surfaces as f64,
        height_sum = height_sum,
        height_hash = height_hash.finish(),
        biome_ms = biome_ms,
        biome_us = biome_ms * 1000.0 / surfaces as f64,
        biome_hash = biome_hash.finish(),
        memory = memory.map_or_else(|| "null".to_string(), |mb| mb.to_string()),
    );
    Ok(())
}
