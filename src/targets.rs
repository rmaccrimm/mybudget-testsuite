//! Helpers for targets and assignment history (SPEC section 18).

use crate::{Response, Server, Value, entry_path, id_of, json};

/// `/plans/{plan}/months/{month}/categories/{category}/assignments` (18.2).
pub fn assignments_path(plan: &str, month: &str, category: &str) -> String {
    format!("{}/assignments", entry_path(plan, month, category))
}

/// `/plans/{plan}/categories/{category}`.
pub fn category_path(plan: &str, category: &str) -> String {
    format!("/plans/{plan}/categories/{category}")
}

/// An assignment as 18.2 lists it.
pub fn assignment(date: &str, amount: i64) -> Value {
    json!({"date": date, "amount": amount})
}

/// A target as 18.3 returns it, with all four fields.
pub fn target(kind: &str, amount: i64, by_date: Option<i64>, start_month: &str) -> Value {
    json!({"type": kind, "amount": amount, "by_date": by_date, "start_month": start_month})
}

/// The three fields 18.5 adds to a month entry, for a month no target applies to.
pub fn no_target() -> Value {
    json!({"target": null, "due": null, "underfunded": null})
}

/// The three fields 18.5 adds to a month entry, for a month `target` applies to.
pub fn targeted(target: &Value, due: &str, underfunded: i64) -> Value {
    json!({"target": target, "due": due, "underfunded": underfunded})
}

impl Server {
    /// `GET` a category's assignments for a month (18.2), asserting `200` and an array.
    pub fn assignments(&self, plan: &str, month: &str, category: &str) -> Vec<Value> {
        self.list(&assignments_path(plan, month, category))
    }

    /// `GET /plans/{plan}/categories/{category}`, asserting `200`.
    pub fn category(&self, plan: &str, category: &str) -> Value {
        self.get_json(&category_path(plan, category))
    }

    /// `PATCH` a category with `{"target": target}`, whatever the outcome.
    pub fn patch_target(&self, plan: &str, category: &str, target: Value) -> Response {
        self.patch(&category_path(plan, category), &json!({ "target": target }))
    }

    /// `PATCH` a category with `{"target": target}`, asserting `200`; returns the category.
    pub fn set_target(&self, plan: &str, category: &str, target: Value) -> Value {
        self.patch_ok(&category_path(plan, category), &json!({ "target": target }))
    }

    /// Everything section 18 adds to what a plan serves, for `months`: each category's
    /// `target`, its assignments and month entry fields in each month, and each month's
    /// `underfunded`.
    pub fn history(&self, plan: &str, months: &[String]) -> Value {
        let mut out = serde_json::Map::new();
        for group in self.groups(plan) {
            for category in group["categories"].as_array().cloned().unwrap_or_default() {
                let id = id_of(&category);
                let mut each = serde_json::Map::new();
                each.insert("target".into(), category["target"].clone());
                for month in months {
                    let entry = self.month_entry(plan, month, &id);
                    each.insert(
                        month.clone(),
                        json!({
                            "assignments": self.assignments(plan, month, &id),
                            "target": entry["target"],
                            "due": entry["due"],
                            "underfunded": entry["underfunded"],
                        }),
                    );
                }
                out.insert(format!("category {id}"), Value::Object(each));
            }
        }
        for month in months {
            out.insert(
                format!("month {month}"),
                self.month(plan, month)["underfunded"].clone(),
            );
        }
        Value::Object(out)
    }
}

/// 11.8's plan, which section 18's examples start from: Checking with 3000.00 from
/// 2026-10-01; Everyday holding Groceries, Rent and Dining; October assigning 400.00,
/// 1200.00 and 50.00 to them and November 1200.00 to Rent; 120.00 spent on Groceries on
/// 2026-10-04 and 80.00 on Dining on 2026-10-11.
pub struct Example {
    pub plan: String,
    pub checking: String,
    pub everyday: String,
    pub groceries: String,
    pub rent: String,
    pub dining: String,
}

impl Example {
    pub fn new(server: &Server) -> Example {
        let plan = server.plan_id("Household");
        let checking = id_of(&server.create_account(
            &plan,
            &json!({"name": "Checking", "type": "checking", "starting_balance": 3000000,
                    "starting_date": "2026-10-01"}),
        ));
        let everyday = id_of(&server.create_group(&plan, "Everyday"));
        let groceries = id_of(&server.create_category(&plan, &everyday, "Groceries"));
        let rent = id_of(&server.create_category(&plan, &everyday, "Rent"));
        let dining = id_of(&server.create_category(&plan, &everyday, "Dining"));
        server.assign(&plan, "2026-10", &groceries, 400000);
        server.assign(&plan, "2026-10", &rent, 1200000);
        server.assign(&plan, "2026-10", &dining, 50000);
        server.assign(&plan, "2026-11", &rent, 1200000);
        for (date, amount, category) in [
            ("2026-10-04", -120000, &groceries),
            ("2026-10-11", -80000, &dining),
        ] {
            server.create_transaction(
                &plan,
                &json!({"account_id": checking, "date": date, "amount": amount,
                        "category_id": category}),
            );
        }
        Example {
            plan,
            checking,
            everyday,
            groceries,
            rent,
            dining,
        }
    }

    /// The category object 18.3's examples show for Groceries, with `target`.
    pub fn groceries_with(&self, target: Value) -> Value {
        json!({"id": self.groceries, "group_id": self.everyday, "name": "Groceries",
               "hidden": false, "note": null, "payment_account_id": null, "target": target})
    }

    /// Spends `amount` (negative) from Checking on `date` with `category`.
    pub fn spend(&self, server: &Server, date: &str, amount: i64, category: &str) -> Value {
        server.create_transaction(
            &self.plan,
            &json!({"account_id": self.checking, "date": date, "amount": amount,
                    "category_id": category}),
        )
    }
}
