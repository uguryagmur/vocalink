#!/bin/bash
# Makes ui/vendor/prosemirror.js, the editor library, from pinned versions. Only
# needed to change the version: the result is kept in git, so building VocalInk
# needs neither node nor the internet.
set -euo pipefail
cd "$(dirname "$0")/.."
out=$PWD/ui/vendor
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
npm init -y >/dev/null
npm install --silent --ignore-scripts=false --save-exact \
    prosemirror-commands@1.7.3 prosemirror-history@1.5.3 prosemirror-keymap@1.2.3 \
    prosemirror-model@1.26.0 prosemirror-state@1.4.4 prosemirror-transform@1.14.0 \
    prosemirror-view@1.46.0 esbuild@0.28.2 \
    orderedmap@2.1.1 rope-sequence@1.3.4 w3c-keyname@2.2.8
for part in commands history keymap model state transform view; do
    echo "export * from \"prosemirror-$part\";"
done >entry.js
npx esbuild entry.js --bundle --format=esm --target=safari17 --charset=utf8 \
    --legal-comments=none --banner:js="// ProseMirror (MIT licence, see prosemirror.LICENSE). Made by tools/vendor-prosemirror.sh; do not edit." \
    --outfile="$out/prosemirror.js"
{
    echo "ui/vendor/prosemirror.js contains these packages:"
    npm ls --all --parseable 2>/dev/null | grep -E 'prosemirror|orderedmap|rope-sequence|w3c-keyname' |
        while read -r dir; do node -p "const p=require('$dir/package.json'); '  '+p.name+' '+p.version+' ('+p.license+')'"; done | sort -u
    echo
    cat node_modules/prosemirror-view/LICENSE
} >"$out/prosemirror.LICENSE"
