// A door that gets opened while it is locked. Its state is a plain enum, so the
// history shows the names.
use std::ptr::{addr_of, addr_of_mut};

#[allow(dead_code)]
#[repr(i8)]
enum Door {
    Broken = -1,
    Closed = 0,
    Open = 1,
    Locked = 2,
}

static mut DOOR: Door = Door::Closed;

#[inline(never)]
fn lock() {
    unsafe { *addr_of_mut!(DOOR) = Door::Locked }
}

#[inline(never)]
fn push() {
    // the mistake: it doesn't check if the door is locked
    unsafe { *addr_of_mut!(DOOR) = Door::Open }
}

#[inline(never)]
fn kick() {
    unsafe { *addr_of_mut!(DOOR) = Door::Broken }
}

fn main() {
    println!("{}", addr_of!(DOOR) as usize);
    lock();
    push();
    kick();
}
