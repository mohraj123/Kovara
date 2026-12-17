//! CT-47 / CT-009 — category-specific price bounds.
#![cfg(test)]

use kovara_price_vault::{Error, PriceVault, MAX_PRICE};
use soroban_sdk::{testutils::Address as _, Address, Env, Symbol};

struct Ctx {
    env: Env,
    id: Address,
    admin: Address,
    submitter: Address,
}

fn setup() -> Ctx {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let submitter = Address::generate(&env);
    let id = env.register(PriceVault, ());
    env.as_contract(&id, || {
        PriceVault::initialize(env.clone(), admin.clone()).unwrap();
    });
    Ctx { env, id, admin, submitter }
}

fn assert_boundary(ctx: &Ctx, category: &str, max: u32) {
    let env = &ctx.env;
    env.as_contract(&ctx.id, || {
        let food = Symbol::new(env, category);
        let us = Symbol::new(env, "US");
        PriceVault::set_category_max_price(env.clone(), ctx.admin.clone(), food.clone(), Some(max)).unwrap();
        assert_eq!(PriceVault::get_category_max_price(env.clone(), food.clone()), max);
        assert_eq!(
            PriceVault::submit(env.clone(), ctx.submitter.clone(), us.clone(), food.clone(), (max + 1) as i128, 1000, 3600).unwrap_err(),
            Error::CategoryPriceExceeded
        );
        PriceVault::submit(env.clone(), ctx.submitter.clone(), us, food, max as i128, 1000, 3600).unwrap();
    });
}

#[test]
fn default_is_global_max() {
    let ctx = setup();
    ctx.env.as_contract(&ctx.id, || {
        assert_eq!(
            PriceVault::get_category_max_price(ctx.env.clone(), Symbol::new(&ctx.env, "Food")),
            MAX_PRICE
        );
    });
}

#[test]
fn configured_limit_and_boundary() {
    let ctx = setup();
    assert_boundary(&ctx, "Food", 500);
}

#[test]
fn cannot_exceed_global_ceiling() {
    let ctx = setup();
    ctx.env.as_contract(&ctx.id, || {
        assert_eq!(
            PriceVault::set_category_max_price(
                ctx.env.clone(),
                ctx.admin.clone(),
                Symbol::new(&ctx.env, "Food"),
                Some(MAX_PRICE + 1)
            )
            .unwrap_err(),
            Error::ValueAboveMaximum
        );
    });
}
