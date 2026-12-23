// SPDX-License-Identifier: GPL-3.0-or-later
//! `player.rs` without the rest of the driver.

mod link {
    pub fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        mutex.lock().unwrap()
    }
}
#[path = "../src/player.rs"]
mod player;

use player::Player;

/// One test, because the numbers are shared by the whole process.
#[test]
fn numbers_are_distinct_and_reused() {
    let mut players: Vec<_> = (0..32).map(|_| Player::new().unwrap()).collect();
    assert!(players.iter().map(Player::number).eq(0..32));
    assert!(Player::new().is_none());
    drop(players.remove(1));
    assert_eq!(Player::new().unwrap().number(), 1);
    drop(players);
    assert_eq!(Player::new().unwrap().number(), 0);
}
