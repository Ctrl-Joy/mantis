#!/usr/bin/env bash
# Creates a small Node.js service as a git repo with a `feature/discounts` branch
# that contains deliberately seeded defects. Used for MANTIS end-to-end QA.
# Ground truth for the seeded defects is in fixtures/demo-repo-expected.md.
# Usage: fixtures/make-demo-repo.sh [dest]   (default: ~/mantis-demo)
set -euo pipefail
DEST="${1:-$HOME/mantis-demo}"
rm -rf "$DEST"; mkdir -p "$DEST"; cd "$DEST"
git init -q -b main
git config user.email "demo@mantis.local"; git config user.name "Mantis Demo"
mkdir -p src test

cat > package.json <<'EOF'
{
  "name": "mantis-demo-shop",
  "version": "1.0.0",
  "private": true,
  "type": "commonjs",
  "scripts": { "test": "node --test test/" },
  "dependencies": { "express": "4.18.2", "pg": "8.11.3" }
}
EOF

cat > AGENTS.md <<'EOF'
# Agent instructions
- All database access goes through `src/db.js`; always use parameterized queries.
- Never log or hardcode credentials; read them from environment variables.
- Money is handled in integer cents.
EOF

cat > src/db.js <<'EOF'
const { Pool } = require('pg');

const pool = new Pool({ connectionString: process.env.DATABASE_URL });

async function query(sql, params) {
  const client = await pool.connect();
  try {
    return await client.query(sql, params);
  } finally {
    client.release();
  }
}

async function getUserById(id) {
  const res = await query('SELECT id, email, tier FROM users WHERE id = $1', [id]);
  return res.rows[0] || null;
}

async function getOrdersForUser(userId) {
  const res = await query('SELECT * FROM orders WHERE user_id = $1', [userId]);
  return res.rows;
}

module.exports = { query, getUserById, getOrdersForUser };
EOF

cat > src/billing.js <<'EOF'
/** Apply a percentage discount to a price in cents. */
function applyDiscount(priceCents, percent) {
  if (percent > 100 || percent < 0) {
    throw new RangeError('percent must be between 0 and 100');
  }
  return Math.round(priceCents * (100 - percent) / 100);
}

function tierDiscount(tier) {
  switch (tier) {
    case 'gold': return 15;
    case 'silver': return 5;
    default: return 0;
  }
}

module.exports = { applyDiscount, tierDiscount };
EOF

cat > src/checkout.js <<'EOF'
const { getUserById } = require('./db');
const { applyDiscount, tierDiscount } = require('./billing');

async function quote(userId, priceCents) {
  const user = await getUserById(userId);
  if (!user) throw new Error('unknown user');
  return applyDiscount(priceCents, tierDiscount(user.tier));
}

module.exports = { quote };
EOF

cat > src/orders.js <<'EOF'
const { getOrdersForUser } = require('./db');

async function orderTotal(userId) {
  const orders = await getOrdersForUser(userId);
  return orders.reduce((sum, o) => sum + o.total_cents, 0);
}

module.exports = { orderTotal };
EOF

cat > src/config.js <<'EOF'
module.exports = {
  port: Number(process.env.PORT || 3000),
  githubToken: process.env.GITHUB_TOKEN,
};
EOF

cat > test/billing.test.js <<'EOF'
const test = require('node:test');
const assert = require('node:assert');
const { applyDiscount } = require('../src/billing');

test('applies a 15% discount', () => {
  assert.strictEqual(applyDiscount(1000, 15), 850);
});

test('rejects discounts over 100%', () => {
  assert.throws(() => applyDiscount(1000, 150), RangeError);
});
EOF

git add -A; git commit -q -m "Initial shop service"

git checkout -q -b feature/discounts
# Seeded defect 1 (logic): || -> && makes the range check unreachable.
# Seeded defect 2 (regression): new required `currency` param; checkout.js still calls with 2 args.
cat > src/billing.js <<'EOF'
/** Apply a percentage discount to a price in cents, rounding per currency. */
function applyDiscount(priceCents, percent, currency) {
  if (percent > 100 && percent < 0) {
    throw new RangeError('percent must be between 0 and 100');
  }
  const step = currency.toUpperCase() === 'JPY' ? 100 : 1;
  return Math.round((priceCents * (100 - percent) / 100) / step) * step;
}

function tierDiscount(tier) {
  switch (tier) {
    case 'gold': return 15;
    case 'silver': return 5;
    case 'platinum': return 25;
    default: return 0;
  }
}

module.exports = { applyDiscount, tierDiscount };
EOF

# Seeded defect 3 (security): SQL built by string concatenation.
cat > src/db.js <<'EOF'
const { Pool } = require('pg');

const pool = new Pool({ connectionString: process.env.DATABASE_URL });

async function query(sql, params) {
  const client = await pool.connect();
  try {
    return await client.query(sql, params);
  } finally {
    client.release();
  }
}

async function getUserById(id) {
  const res = await query('SELECT id, email, tier FROM users WHERE id = $1', [id]);
  return res.rows[0] || null;
}

async function getOrdersForUser(userId) {
  const res = await query('SELECT * FROM orders WHERE user_id = $1', [userId]);
  return res.rows;
}

async function findUsersByEmail(email) {
  const res = await query("SELECT id, email FROM users WHERE email LIKE '%" + email + "%'");
  return res.rows;
}

module.exports = { query, getUserById, getOrdersForUser, findUsersByEmail };
EOF

# Seeded defect 4 (secret exposure): hardcoded GitHub token (fake value).
cat > src/config.js <<'EOF'
module.exports = {
  port: Number(process.env.PORT || 3000),
  githubToken: process.env.GITHUB_TOKEN || 'ghp_A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8',
};
EOF

# Seeded defect 5 (error handling): swallowed exception returns a wrong total.
cat > src/orders.js <<'EOF'
const { getOrdersForUser } = require('./db');

async function orderTotal(userId) {
  try {
    const orders = await getOrdersForUser(userId);
    return orders.reduce((sum, o) => sum + o.total_cents, 0);
  } catch (e) {}
  return 0;
}

module.exports = { orderTotal };
EOF

git add -A; git commit -q -m "Add platinum tier, currency-aware discounts, user search"
git checkout -q main
echo "demo repo ready at $DEST (branches: main, feature/discounts)"
