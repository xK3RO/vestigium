// A room that cools below zero, and then a fix that reads the wrong unit.
// The temperature is a decimal and can be negative, so its type matters.
use std::ptr::{addr_of, addr_of_mut};

static mut DEGREES: f32 = 1.5;

#[inline(never)]
fn cool(by: f32) {
    unsafe { *addr_of_mut!(DEGREES) -= by }
}

#[inline(never)]
fn set_from_sensor(fahrenheit: f32) {
    unsafe { *addr_of_mut!(DEGREES) = fahrenheit }
}

fn main() {
    println!("{}", addr_of!(DEGREES) as usize);
    cool(1.25);
    cool(2.5);
    set_from_sensor(28.4);
}
