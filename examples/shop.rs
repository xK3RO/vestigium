// A sale that takes stock from the wrong shelf. The item count is a field of
// one shelf in an array, so it is watched as SHOP.shelves[1].stock.
use std::ptr::{addr_of, addr_of_mut};

struct Shelf {
    price: u64,
    stock: u16,
}

struct Shop {
    sales: u32,
    shelves: [Shelf; 3],
}

static mut SHOP: Shop = Shop {
    sales: 0,
    shelves: [
        Shelf {
            price: 5,
            stock: 10,
        },
        Shelf {
            price: 8,
            stock: 20,
        },
        Shelf {
            price: 2,
            stock: 30,
        },
    ],
};

#[inline(never)]
fn sell(shelf: usize, count: u16) {
    let shop = unsafe { &mut *addr_of_mut!(SHOP) };
    shop.sales += 1;
    shop.shelves[shelf].stock -= count;
}

#[inline(never)]
fn restock(shelf: usize) {
    let shop = unsafe { &mut *addr_of_mut!(SHOP) };
    shop.shelves[shelf].stock = 20;
}

fn main() {
    println!("{}", unsafe { addr_of!(SHOP.shelves[1].stock) } as usize);
    sell(0, 1);
    sell(1, 3);
    // This one was meant for shelf 2.
    sell(1, 6);
    restock(1);
    let shop = unsafe { &*addr_of!(SHOP) };
    assert_eq!((shop.sales, shop.shelves[1].price), (3, 8));
}
