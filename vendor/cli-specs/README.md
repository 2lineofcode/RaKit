# CLI completion metadata

Static metadata derived from [withfig/autocomplete](https://github.com/withfig/autocomplete/tree/aef52acff84c45edde61ae610cc2c964802b9a38), revision `aef52acff84c45edde61ae610cc2c964802b9a38` (MIT; see LICENSE).

684 command names. The importer reads TypeScript AST literals and relative constants; it never imports/executes upstream modules or generators. Object-literal `completionSpec` wrappers are extracted without invoking their function. Unsupported executable/dynamic declarations are omitted, so this is not the full Fig runtime.

`index.json` points to individually gzip-compressed records in `specs.bin`. Rust loads and caches only the command currently being completed, off the UI thread. No network requests or command execution are performed for these static suggestions. Upstream descriptions remain English.

Regenerate using the pinned upstream checkout:

```sh
node scripts/import-cli-specs.mjs /path/to/autocomplete/src src-tauri/vendor/cli-specs/specs.bin
```

Supported metadata: subcommands, options/aliases, option arguments, positional/variadic arguments, static choices, and file/folder templates. Dynamic generators, branch/container/resource queries, loadSpec callbacks and program-version detection are not run. The actual executable remains responsible for validating commands and options.
