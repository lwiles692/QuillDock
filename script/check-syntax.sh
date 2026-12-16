#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p .build
"${CC:-cc}" -Wall -Wextra -Werror -std=c17 -O1 -g -fsanitize=address,undefined \
  syntax/syntax.c syntax/check.c -o .build/check-syntax
.build/check-syntax
"${CC:-cc}" -Wall -Wextra -Werror -std=c17 -O1 -g -fsanitize=address,undefined \
  syntax/json.c syntax/check_json.c -o .build/check-json
.build/check-json
"${CC:-cc}" -Wall -Wextra -Werror -std=c17 -O1 -g -fsanitize=address,undefined \
  syntax/edit.c syntax/check_edit.c -o .build/check-edit
.build/check-edit
