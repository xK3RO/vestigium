// A score that a bonus overwrites instead of adding to. It has source lines,
// because it is compiled with debug info. The score's address is printed,
// since the compiler picks it.
use std::ptr::{addr_of, addr_of_mut};

static mut SCORE: u32 = 100;

#[inline(never)]
fn add_points(points: u32) {
    unsafe { *addr_of_mut!(SCORE) += points }
}

#[inline(never)]
fn add_bonus(bonus: u32) {
    unsafe { *addr_of_mut!(SCORE) = bonus }
}

fn main() {
    println!("{}", addr_of!(SCORE) as usize);
    add_points(5);
    add_bonus(20);
    add_points(7);
}
