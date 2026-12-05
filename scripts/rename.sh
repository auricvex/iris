#!/usr/bin/env bash
# Rename this template to a new crate name.
#
# Usage: scripts/rename.sh <new-kebab-name>
# Example: scripts/rename.sh my-cool-lib
#
# Replaces, everywhere in the repo (except .git/ and target/):
#   rust-library-template -> <new-kebab-name>
#   rust_library_template -> <new-snake-name>
#   Rust Library Template -> <New Title Case Name>
#   auricvex/rust-library-template -> auricvex/<new-kebab-name>
# and renames crates/rust-library-template -> crates/<new-kebab-name>.
#
# Run it before you add your own code, then run `just ci`.
set -euo pipefail

OLD_KEBAB="rust-library-template"
OLD_SNAKE="rust_library_template"
OLD_TITLE="Rust Library Template"

if [ "$#" -ne 1 ] || [ -z "$1" ]; then
    echo "usage: $0 <new-kebab-name>" >&2
    echo "example: $0 my-cool-lib" >&2
    exit 1
fi

NEW_KEBAB="$1"
NEW_SNAKE="${NEW_KEBAB//-/_}"

# Title Case: split on '-', capitalize each word, join with spaces.
NEW_TITLE=""
for word in ${NEW_KEBAB//-/ }; do
    first="$(printf '%s' "$word" | cut -c1 | tr '[:lower:]' '[:upper:]')"
    rest="$(printf '%s' "$word" | cut -c2-)"
    NEW_TITLE="${NEW_TITLE:+$NEW_TITLE }$first$rest"
done

if [ "$NEW_KEBAB" = "$OLD_KEBAB" ]; then
    echo "error: new name is the same as the template name" >&2
    exit 1
fi

if [ -d "crates/$NEW_KEBAB" ]; then
    echo "error: crates/$NEW_KEBAB already exists" >&2
    exit 1
fi

if ! git rev-parse --show-toplevel >/dev/null 2>&1; then
    echo "error: run this script from the repository root" >&2
    exit 1
fi

echo "Renaming $OLD_KEBAB -> $NEW_KEBAB ($NEW_SNAKE, $NEW_TITLE)"

# Replace in all tracked files except .git/ and target/.
# The script itself is excluded: rewriting it while it runs would
# corrupt the running script.
git grep -l -e "$OLD_KEBAB" -e "$OLD_SNAKE" -e "$OLD_TITLE" -- ':!target' ':!scripts/rename.sh' | while IFS= read -r file; do
    sed -i \
        -e "s/$OLD_TITLE/$NEW_TITLE/g" \
        -e "s/$OLD_KEBAB/$NEW_KEBAB/g" \
        -e "s/$OLD_SNAKE/$NEW_SNAKE/g" \
        "$file"
done

git mv "crates/$OLD_KEBAB" "crates/$NEW_KEBAB"

echo "Done. Run 'just ci' to verify, then commit the rename."
