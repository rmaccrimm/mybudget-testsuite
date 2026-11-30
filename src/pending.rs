//! Helpers for pending imports (SPEC section 19), the file fingerprints they check (19.4),
//! and the preview's dry run (17.16). Also the SHA-256 that fingerprints are written with,
//! so the suite needs no crate for it.

use crate::{Response, Server, Value, base64, json};

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const H0: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// SHA-256 of `data` (FIPS 180-4).
fn sha256(data: &[u8]) -> [u8; 32] {
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut h = H0;
    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }

    let mut out = [0u8; 32];
    for (chunk, word) in out.chunks_exact_mut(4).zip(h) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// The SHA-256 of `data` as 64 lowercase hex digits: a file's fingerprint (19.4), given
/// `data` as the file's bytes.
pub fn sha256_hex(data: &[u8]) -> String {
    sha256(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// A one-transaction bank file, unlike any other `numbered_file(n)`: its account is `n` and
/// its transaction's `FITID` is `N<n>`, so two of them never have the same bytes, and so
/// never the same fingerprint (19.4).
pub fn numbered_file(n: u32) -> Vec<u8> {
    crate::ofx1(&[crate::bank_stmt(
        &n.to_string(),
        &crate::trn(&format!("N{n}"), "20261005", "-5.00", "SHOP"),
    )])
}

/// The `outcome` of each of a statement's transactions in a preview, in order (17.16).
pub fn outcomes_of(stmt: &Value) -> Vec<Value> {
    stmt["transactions"]
        .as_array()
        .unwrap_or_else(|| panic!("the statement has no `transactions` array: {stmt}"))
        .iter()
        .map(|t| t.get("outcome").cloned().unwrap_or(Value::Null))
        .collect()
}

impl Server {
    /// `POST /plans/{plan}/pending-imports` with `body`, whatever the outcome.
    pub fn add_pending_body(&self, plan: &str, body: &Value) -> Response {
        self.post(&format!("/plans/{plan}/pending-imports"), body)
    }

    /// Adds `file` to `plan` as a pending import named `file_name`, for `account` (a
    /// string, or `null` for none), whatever the outcome.
    pub fn pending_attempt(
        &self,
        plan: &str,
        file: &[u8],
        file_name: &str,
        account: Value,
    ) -> Response {
        self.add_pending_body(
            plan,
            &json!({"file": base64(file), "file_name": file_name, "account_id": account}),
        )
    }

    /// Adds `file` as a pending import, asserting `201`; returns the pending import.
    pub fn add_pending(&self, plan: &str, file: &[u8], file_name: &str, account: Value) -> Value {
        let res = self.pending_attempt(plan, file, file_name, account.clone());
        assert_eq!(
            res.status,
            201,
            "adding {file_name} for {account} to {plan}: {}",
            res.text()
        );
        res.json()
    }

    /// `GET /plans/{plan}/pending-imports`, asserting `200`; returns the list.
    pub fn pending_list(&self, plan: &str) -> Vec<Value> {
        self.list(&format!("/plans/{plan}/pending-imports"))
    }

    /// `GET /plans/{plan}/pending-imports/{id}`, whatever the outcome.
    pub fn pending_get(&self, plan: &str, id: &str) -> Response {
        self.get(&format!("/plans/{plan}/pending-imports/{id}"))
    }

    /// `DELETE /plans/{plan}/pending-imports/{id}`, whatever the outcome.
    pub fn dismiss_pending(&self, plan: &str, id: &str) -> Response {
        self.delete(&format!("/plans/{plan}/pending-imports/{id}"))
    }

    /// The preview (17.6) of a pending import, given `pending_import_id`, whatever the
    /// outcome.
    pub fn preview_pending(&self, plan: &str, id: &str) -> Response {
        self.post(
            &format!("/plans/{plan}/imports/preview"),
            &json!({"pending_import_id": id}),
        )
    }

    /// The import (17.7) of a pending import, given `pending_import_id` and `statements`,
    /// whatever the outcome.
    pub fn import_pending(&self, plan: &str, id: &str, statements: Value) -> Response {
        self.post(
            &format!("/plans/{plan}/imports"),
            &json!({"pending_import_id": id, "statements": statements}),
        )
    }

    /// The dry run (17.16): the preview of `file` with `statements`, whatever the outcome.
    pub fn dry_run(&self, plan: &str, file: &[u8], statements: Value) -> Response {
        self.post(
            &format!("/plans/{plan}/imports/preview"),
            &json!({"file": base64(file), "statements": statements}),
        )
    }

    /// The dry run of `file` with `statements`, asserting `200`; returns the body.
    pub fn dry_run_ok(&self, plan: &str, file: &[u8], statements: Value) -> Value {
        let res = self.dry_run(plan, file, statements.clone());
        assert_eq!(
            res.status,
            200,
            "dry run with statements {statements}: {}",
            res.text()
        );
        res.json()
    }

    /// The dry run of a pending import with `statements`, whatever the outcome.
    pub fn dry_run_pending(&self, plan: &str, id: &str, statements: Value) -> Response {
        self.post(
            &format!("/plans/{plan}/imports/preview"),
            &json!({"pending_import_id": id, "statements": statements}),
        )
    }
}

#[cfg(test)]
mod checks {
    use super::*;

    #[test]
    fn sha256_matches_the_published_test_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            sha256_hex(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }
}
