//! Helpers for the order of category groups and categories (SPEC 7.1, 7.9, 7.10) and of the
//! categories a month lists (SPEC 11.6). Every helper reads the order from `GET` responses,
//! so it shows what a client sees.

use crate::{Server, Value, id_of, ids_of, str_field};

/// Each group's id, and the ids of its categories, in the order `GET categories` lists them
/// (SPEC 7.1): the internal group first, then the plan's own groups in order, each with its
/// categories in their order.
pub fn layout(server: &Server, plan: &str) -> Vec<(String, Vec<String>)> {
    server
        .groups(plan)
        .iter()
        .map(|group| (id_of(group), ids_of(categories_listed_in(group))))
        .collect()
}

/// Like `layout`, but with names instead of ids.
pub fn layout_names(server: &Server, plan: &str) -> Vec<(String, Vec<String>)> {
    server
        .groups(plan)
        .iter()
        .map(|group| {
            let names = categories_listed_in(group)
                .iter()
                .map(|c| str_field(c, "name"))
                .collect();
            (str_field(group, "name"), names)
        })
        .collect()
}

/// The category objects a group object lists in its `categories`, in order.
fn categories_listed_in(group: &Value) -> &[Value] {
    group["categories"]
        .as_array()
        .unwrap_or_else(|| panic!("`categories` is not an array: {group}"))
}

/// The ids of the categories group `group` lists, in order, from `GET categories`.
pub fn category_ids(server: &Server, plan: &str, group: &str) -> Vec<String> {
    layout(server, plan)
        .into_iter()
        .find(|(id, _)| id == group)
        .map(|(_, categories)| categories)
        .unwrap_or_else(|| panic!("group {group} is not listed"))
}

/// The ids of the categories month `month`'s `categories` lists, in order (SPEC 11.6).
pub fn month_category_ids(server: &Server, plan: &str, month: &str) -> Vec<String> {
    let body = server.month(plan, month);
    body["categories"]
        .as_array()
        .unwrap_or_else(|| panic!("`categories` is not an array: {body}"))
        .iter()
        .map(|entry| str_field(entry, "category_id"))
        .collect()
}

/// Asserts that a category object, from any response, has no `position` field (SPEC 7.9).
pub fn assert_no_position_field(category: &Value, what: &str) {
    assert!(
        category.get("position").is_none(),
        "{what}: a category object has a `position` field: {category}"
    );
}
