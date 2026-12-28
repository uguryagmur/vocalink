//! How many threads the AI models get: 70 % of the computer's cores, which
//! leaves the rest for the editor and the voice, but never more than 8 because
//! more made the speech models slower when measured (8 cores, 16 threads: 11 and
//! 16 threads were both behind 8). `VOCALINK_THREADS` overrides it.

pub fn for_ai() -> i32 {
    let wanted = std::env::var("VOCALINK_THREADS")
        .ok()
        .and_then(|v| v.parse().ok());
    wanted
        .filter(|&n| n > 0)
        .unwrap_or_else(|| share(std::thread::available_parallelism().map_or(4, |n| n.get())))
}

/// 70 % of `cores`, rounded to the nearest whole thread, between 1 and 8.
fn share(cores: usize) -> i32 {
    ((cores * 7 + 5) / 10).clamp(1, 8) as i32
}

#[cfg(test)]
mod tests {
    #[test]
    fn seventy_percent_of_the_cores_up_to_eight() {
        let shares: Vec<i32> = [1, 2, 4, 8, 10, 12, 16].map(super::share).to_vec();
        assert_eq!(shares, [1, 1, 3, 6, 7, 8, 8]);
    }
}
