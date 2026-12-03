#!/usr/bin/env bash
set -euo pipefail

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m'

fail() { echo -e "${RED}FAIL: $1${NC}"; exit 1; }
pass() { echo -e "${GREEN}PASS: $1${NC}"; }
warn() { echo -e "${YELLOW}WARN: $1${NC}"; }

echo "=== Pre-push gate ==="

# 1. Format
echo "--- cargo fmt ---"
cargo fmt --check || fail "cargo fmt --check"
pass "fmt"

# 2. Clippy (same flags as CI)
echo "--- cargo clippy ---"
cargo clippy --all-targets -- -D warnings 2>&1 || fail "clippy"
pass "clippy"

# 3. Tests
echo "--- cargo test ---"
cargo test 2>&1 || fail "tests"
pass "tests"

# 4. Check all pub fn in src/ have at least one #[test] in same file
echo "--- pub fn coverage check ---"
MISSING=0
for file in $(find src -name '*.rs' ! -path '*/main.rs'); do
    # Skip files that are just module declarations
    if ! grep -q 'pub fn\|pub const fn' "$file" 2>/dev/null; then
        continue
    fi

    # Check file has #[cfg(test)] module
    if ! grep -q '#\[cfg(test)\]' "$file" 2>/dev/null; then
        warn "$file has pub functions but no #[cfg(test)] module"
        MISSING=1
        continue
    fi

    # Extract pub fn names (not in test module)
    PUB_FNS=$(sed -n '1,/#\[cfg(test)\]/p' "$file" | grep -oP 'pub\s+(const\s+)?fn\s+\K[a-z_][a-z0-9_]*' || true)

    for fn_name in $PUB_FNS; do
        # Check if function name appears in test module (called or referenced)
        TEST_SECTION=$(sed -n '/#\[cfg(test)\]/,$p' "$file")
        if ! echo "$TEST_SECTION" | grep -q "$fn_name"; then
            # Also check integration tests
            if ! grep -rq "$fn_name" tests/ 2>/dev/null; then
                warn "$file: pub fn $fn_name has no test reference"
                MISSING=1
            fi
        fi
    done
done

if [ "$MISSING" -eq 1 ]; then
    warn "Some pub functions lack test coverage (non-blocking)"
else
    pass "all pub functions referenced in tests"
fi

# 5. Check no TODO FIXME in staged changes (except TODO HUMAN)
echo "--- no stale TODO/FIXME ---"
STAGED_TODOS=$(git diff --cached --diff-filter=ACM -- '*.rs' | grep -E '^\+.*\b(TODO|FIXME)\b' | grep -v 'TODO HUMAN' | grep -v '#\[cfg' || true)
if [ -n "$STAGED_TODOS" ]; then
    warn "Found TODO/FIXME in staged changes (non-blocking):"
    echo "$STAGED_TODOS"
fi

# 6. Check no println! or dbg! in non-test code
echo "--- no debug prints ---"
DEBUG_PRINTS=$(find src -name '*.rs' -exec grep -Hn '\bprintln!\|dbg!' {} \; | grep -v '#\[cfg(test)\]' | grep -v 'mod tests' || true)
# Filter: only flag lines NOT inside test modules
REAL_DEBUG=""
for file in $(find src -name '*.rs'); do
    TEST_LINE=$(grep -n '#\[cfg(test)\]' "$file" | head -1 | cut -d: -f1 || echo "99999")
    if [ "$TEST_LINE" = "99999" ]; then
        # No test module, check whole file
        HITS=$(grep -Hn '\bprintln!\|dbg!' "$file" || true)
    else
        # Only check lines before test module
        HITS=$(head -n "$((TEST_LINE - 1))" "$file" | grep -Hn '\bprintln!\|dbg!' || true)
    fi
    if [ -n "$HITS" ]; then
        REAL_DEBUG+="$file: $HITS"$'\n'
    fi
done
if [ -n "$REAL_DEBUG" ]; then
    warn "Found println!/dbg! in production code (non-blocking):"
    echo "$REAL_DEBUG"
else
    pass "no debug prints in production code"
fi

# 7. unsafe audit — list all unsafe blocks
echo "--- unsafe audit ---"
UNSAFE_COUNT=$(grep -rn 'unsafe' src/ --include='*.rs' | grep -v '#\[cfg(test)\]' | grep -v '// SAFETY:' | grep -c 'unsafe' || echo "0")
SAFETY_COMMENTS=$(grep -rn '// SAFETY:' src/ --include='*.rs' | grep -c 'SAFETY' || echo "0")
echo "  unsafe usages: $UNSAFE_COUNT | SAFETY comments: $SAFETY_COMMENTS"
if [ "$UNSAFE_COUNT" -gt 0 ] && [ "$SAFETY_COMMENTS" -eq 0 ]; then
    warn "unsafe blocks without SAFETY comments"
fi

echo ""
echo -e "${GREEN}=== All gates passed ===${NC}"
