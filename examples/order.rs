// An order that goes back to unpaid, and is then paid with the wrong amount.
// An enum's variants share one place in memory, so the other ones show up too.
use std::ptr::{addr_of, addr_of_mut};

#[allow(dead_code)]
enum Order {
    Empty,
    Waiting(u32),
    Paid { cents: i32, receipt: u32 },
}

static mut ORDER: Order = Order::Empty;

#[inline(never)]
fn wait(minutes: u32) {
    unsafe { *addr_of_mut!(ORDER) = Order::Waiting(minutes) }
}

#[inline(never)]
fn pay(cents: i32, receipt: u32) {
    unsafe { *addr_of_mut!(ORDER) = Order::Paid { cents, receipt } }
}

fn main() {
    println!("{}", addr_of!(ORDER) as usize);
    pay(1250, 7);
    wait(30);
    pay(-1250, 8);
}
