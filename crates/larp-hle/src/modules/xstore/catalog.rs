//! Synthetic, unowned products for exercising a title's store UI offline.
//! ABI field order follows the public XStoreProduct/XStoreSku documentation:
//! https://learn.microsoft.com/gaming/gdk/docs/reference/system/xstore/structs/xstoreproduct
//! No account, entitlement, service URL or game content is part of this catalog.

use std::ffi::{CStr, c_char, c_void};
use std::ptr::null;

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Price {
    pub base_price: f32,
    pub price: f32,
    pub recurrence_price: f32,
    pub currency_code: *const c_char,
    pub formatted_base_price: [u8; 16],
    pub formatted_price: [u8; 16],
    pub formatted_recurrence_price: [u8; 16],
    pub is_on_sale: bool,
    pub sale_end_date: i64,
}

#[repr(C)]
pub(super) struct CollectionData {
    acquired_date: i64,
    start_date: i64,
    end_date: i64,
    is_trial: bool,
    trial_time_remaining: u32,
    pub quantity: u32,
    campaign_id: *const c_char,
    developer_offer_id: *const c_char,
}

#[repr(C)]
pub(super) struct SubscriptionInfo {
    has_trial_period: bool,
    trial_period_unit: u32,
    trial_period: u32,
    billing_period_unit: u32,
    billing_period: u32,
}

#[repr(C)]
pub(super) struct Sku {
    pub sku_id: *const c_char,
    title: *const c_char,
    description: *const c_char,
    language: *const c_char,
    pub price: Price,
    is_trial: bool,
    pub is_in_user_collection: bool,
    pub collection_data: CollectionData,
    is_subscription: bool,
    subscription_info: SubscriptionInfo,
    bundled_skus_count: u32,
    bundled_skus: *const *const c_char,
    images_count: u32,
    images: *const c_void,
    videos_count: u32,
    videos: *const c_void,
    availabilities_count: u32,
    availabilities: *const c_void,
}

#[repr(C)]
pub(super) struct Product {
    pub store_id: *const c_char,
    pub title: *const c_char,
    pub description: *const c_char,
    language: *const c_char,
    pub in_app_offer_token: *const c_char,
    link_uri: *const c_char,
    pub product_kind: u32,
    pub price: Price,
    has_digital_download: bool,
    pub is_in_user_collection: bool,
    keywords_count: u32,
    keywords: *const *const c_char,
    pub skus_count: u32,
    pub skus: *const Sku,
    images_count: u32,
    images: *const c_void,
    videos_count: u32,
    videos: *const c_void,
}

// SAFETY: private immutable fixtures; every non-null pointer refers to an
// immutable static C string or SKU. Titles only receive const product views.
unsafe impl Sync for Product {}
// SAFETY: same as Product; SKU pointers refer only to immutable static strings.
unsafe impl Sync for Sku {}

const fn price(value: f32, formatted: &CStr) -> Price {
    // SAFETY: all fields are numbers, bools, byte arrays or raw pointers.
    let mut price: Price = unsafe { std::mem::zeroed() };
    price.base_price = value;
    price.price = value;
    price.currency_code = c"USD".as_ptr();
    let bytes = formatted.to_bytes_with_nul();
    assert!(bytes.len() <= 16);
    let mut i = 0;
    while i < bytes.len() {
        price.formatted_base_price[i] = bytes[i];
        price.formatted_price[i] = bytes[i];
        i += 1;
    }
    price
}

const DESCRIPTION: &CStr =
    c"Offline UI preview only. This sample cannot be purchased or installed.";

const fn sku(title: &CStr, price: Price) -> Sku {
    // SAFETY: no references or enums; zero means unowned with empty arrays.
    let mut sku: Sku = unsafe { std::mem::zeroed() };
    sku.sku_id = c"0010".as_ptr();
    sku.title = title.as_ptr();
    sku.description = DESCRIPTION.as_ptr();
    sku.language = c"en-US".as_ptr();
    sku.price = price;
    sku.collection_data.campaign_id = c"".as_ptr();
    sku.collection_data.developer_offer_id = c"".as_ptr();
    sku
}

static DURABLE: Sku = sku(c"Sample add-on (preview)", price(2.0, c"$2.00"));
static CONSUMABLE: Sku = sku(c"Sample consumable (preview)", price(1.0, c"$1.00"));

const fn product(id: &CStr, offer: &CStr, kind: u32, sku: &'static Sku) -> Product {
    Product {
        store_id: id.as_ptr(),
        title: sku.title,
        description: DESCRIPTION.as_ptr(),
        language: c"en-US".as_ptr(),
        in_app_offer_token: offer.as_ptr(),
        link_uri: c"".as_ptr(),
        product_kind: kind,
        price: sku.price,
        has_digital_download: false,
        is_in_user_collection: false,
        keywords_count: 0,
        keywords: null(),
        skus_count: 1,
        skus: sku,
        images_count: 0,
        images: null(),
        videos_count: 0,
        videos: null(),
    }
}

pub(super) static PRODUCTS: [Product; 2] = [
    product(c"LARPMOCK0001", c"larp.preview.addon", 0x02, &DURABLE),
    product(
        c"LARPMOCK0002",
        c"larp.preview.consumable",
        0x01,
        &CONSUMABLE,
    ),
];

pub(super) fn mask(kinds: u32) -> u32 {
    PRODUCTS.iter().enumerate().fold(0, |mask, (i, product)| {
        mask | (u32::from(product.product_kind & kinds != 0) << i)
    })
}
