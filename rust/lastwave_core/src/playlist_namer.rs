// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Auto-generated unique 1-3 word playlist names.
//!
//! Direct Rust port of `data/naming/PlaylistNamer.kt` using a zero-dependency
//! xorshift64 PRNG.

use std::collections::HashSet;

const ADJECTIVES: &[&str] = &[
    "Crimson", "Violet", "Amber", "Emerald", "Sapphire", "Scarlet", "Ivory", "Obsidian",
    "Cobalt", "Copper", "Golden", "Silver", "Jade", "Ruby", "Indigo", "Pearl",
    "Electric", "Radiant", "Frozen", "Stormy", "Misty", "Blazing", "Frosted", "Luminous",
    "Fading", "Glowing", "Shimmering", "Windswept", "Sunlit", "Moonlit", "Hazy", "Rainswept",
    "Silent", "Restless", "Wild", "Faded", "Quiet", "Wistful", "Feral", "Serene",
    "Fractured", "Wandering", "Distant", "Hollow", "Tender", "Bold", "Gentle", "Dreamy",
    "Midnight", "Lunar", "Solar", "Arctic", "Celestial", "Nocturnal", "Endless", "Ancient",
    "Eternal", "Timeless", "Drifting", "Hidden", "Velvet", "Neon", "Glass", "Forgotten",
];

const NOUNS: &[&str] = &[
    "Horizon", "Orbit", "Nebula", "Eclipse", "Comet", "Nova", "Zenith", "Meridian",
    "Solstice", "Constellation", "Cosmos", "Galaxy", "Halo", "Aurora", "Starlight", "Satellite",
    "Tides", "Storm", "Tempest", "Cascade", "Glacier", "Canyon", "Meadow", "Grove",
    "Summit", "Valley", "Wildfire", "Monsoon", "Frost", "Ember", "Bloom", "Thicket",
    "Harbor", "Lagoon", "Prairie", "Oasis",
    "Phoenix", "Oracle", "Siren", "Valkyrie", "Elysium", "Odyssey", "Atlas", "Titan",
    "Muse", "Chimera",
    "Echo", "Echoes", "Mirage", "Dreams", "Reverie", "Pulse", "Drift", "Wanderlust",
    "Shadows", "Sparks", "Voyage", "Whisper", "Serenade", "Solitude",
    "Skyline", "Twilight", "Daybreak", "Sanctuary", "Labyrinth", "Wilderness",
];

struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn next_unit(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) / ((1u64 << 53) as f64)
    }

    fn pick<'a>(&mut self, items: &'a [&'a str]) -> &'a str {
        items[(self.next_u64() as usize) % items.len()]
    }
}

fn compose_three(rng: &mut Rng) -> String {
    let a1 = rng.pick(ADJECTIVES);
    let mut a2 = rng.pick(ADJECTIVES);
    if a2 == a1 {
        a2 = rng.pick(ADJECTIVES);
    }
    let noun = rng.pick(NOUNS);
    format!("{a1} {a2} {noun}")
}

fn compose_once(rng: &mut Rng) -> String {
    let r = rng.next_unit();
    if r < 0.12 {
        rng.pick(NOUNS).to_owned()
    } else if r < 0.90 {
        format!("{} {}", rng.pick(ADJECTIVES), rng.pick(NOUNS))
    } else {
        compose_three(rng)
    }
}

/// Generates a unique name against `existing_titles` (case-insensitive, trimmed).
pub fn generate_unique_name(existing_titles: &[&str], seed: u64) -> String {
    let taken: HashSet<String> = existing_titles
        .iter()
        .map(|s| s.trim().to_lowercase())
        .collect();
    let mut rng = Rng(if seed == 0 {
        0x9E37_79B9_7F4A_7C15
    } else {
        seed
    });
    let mut candidate = String::new();
    for _ in 0..80 {
        candidate = compose_once(&mut rng);
        if !taken.contains(&candidate.to_lowercase()) {
            return candidate;
        }
    }
    for _ in 0..200 {
        candidate = compose_three(&mut rng);
        if !taken.contains(&candidate.to_lowercase()) {
            return candidate;
        }
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_unique_non_empty_name_without_digits() {
        let first = generate_unique_name(&[], 42);
        let second = generate_unique_name(&[first.as_str()], 42);
        assert!(!first.is_empty());
        assert_ne!(first.to_lowercase(), second.to_lowercase());
        assert!(second.chars().all(|c| c.is_ascii_alphabetic() || c == ' '));
    }
}
