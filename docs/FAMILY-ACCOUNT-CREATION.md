# Atomic family account creation

An administrator can create a local family viewer with access restrictions in the same API operation. This avoids a window in which a new child account exists with unrestricted access while the administrator is still configuring it.

`POST /api/admin/users` (same-origin authenticated local administrator):

```json
{
  "username": "family_viewer",
  "password": "choose-a-local-password",
  "admin": false,
  "restricted": true,
  "libraries": [],
  "max_rating": 0
}
```

This is the recommended default for a new family viewer: no library access and minimum recognized rating tier, until the operator explicitly chooses grants. No unknown or unrated item becomes accessible through a restricted account. A nonempty list of valid local library IDs grants only those libraries subject to the selected tier. `restricted:true` with omitted libraries or max_rating defaults to an empty list or 0 respectively. Duplicate library IDs are deduplicated. Rating tiers are the server's existing conservative US rating policy, 0–4, not legal ages.

All initial fields are validated before commit. Password hashing still uses the existing bounded local Argon2 path; no plaintext password is stored. The account row, restrictions row, rating tier and grants are committed together in one SQLite transaction. An invalid library/rating, ambiguous initial scope or restricted administrator fails without creating the account. Duplicate usernames return conflict without changing existing account or restrictions.

For backward compatibility, **only** omitting all three new scope fields preserves the historical unrestricted account creation API. Explicit unrestricted viewer or administrator may use `restricted:false,libraries:[],max_rating:0`, or `restricted:false` alone. A restricted administrator, nonempty grants/nonzero tier on unrestricted accounts, or scope fields without explicit restricted all fail validation (400). Explicit JSON null is malformed (422); it is not treated as field omission. Existing `PUT /api/admin/users/{id}/access` remains the subsequent policy-management operation. Legacy API callers and local developer CLI account creation retain their prior semantics; new GUI viewer creation should always send the explicit restricted setting, not a separate after-creation access update.

HTTP success remains 201. `GET /api/admin/users` reports the committed restriction/grant/rating fields. Existing login and subsequent per-item ACLs enforce the committed access.

## Acceptance

`cargo test --locked -p hambone-media-server --lib` and `python tests/family_creation_smoke.py` (run against compiled Rust binary; requires pexpect) use temporary generated fixture files and SQLite database. The latter checks simultaneous first-login/create behavior, immediate no-grant and rated-grant enforcement, legacy unrestricted compatibility, explicit adult creation, invalid/ambiguous/duplicate inputs, restricted administrator rejection, non-admin create denial, and the committed database rows through a separate SQLite connection. No personal media or real accounts are involved.
