// A total that a helper changes through a reference, in two calls, one inside the other.
// The bug: a cart with gifts gets its discount twice.
#[inline(never)]
fn take_discount(total: &mut i32) {
    *total -= 10;
}

#[inline(never)]
fn checkout(prices: &[i32], gifts: &[i32]) -> i32 {
    let mut total = 0;
    for price in prices {
        total = total + *price;
    }
    if !gifts.is_empty() {
        total += checkout(gifts, &[]);
        take_discount(&mut total);
    }
    take_discount(&mut total);
    total
}

fn main() {
    std::hint::black_box(checkout(&[30, 12], &[25]));
}
