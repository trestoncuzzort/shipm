#!/bin/sh
# Builds a two-commit repository for one end-to-end case: old.c is
# committed as src/case.c, then new.c replaces it in a second commit.
# usage: make_fixture_repo.sh <case-dir> <dest>
set -eu
case_dir=$1
dest=$2
mkdir -p "$dest/src"
cd "$dest"
git init -q
git config user.name shipm-test
git config user.email shipm-test@example.invalid
git config core.autocrlf false
cp "$case_dir/old.c" src/case.c
git add src/case.c
git commit -q -m old
cp "$case_dir/new.c" src/case.c
git add src/case.c
git commit -q -m new
