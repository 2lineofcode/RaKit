# AccessKit macOS adapter

This is the macOS adapter for [AccessKit](https://accesskit.dev/). It exposes an AccessKit accessibility tree through the Cocoa `NSAccessibility` protocol.

## Known issues

- The selected state of ListBox items is not reported ([#520](https://github.com/AccessKit/accesskit/issues/520))

## Backport RaKit Native

Crate ini memakai AccessKit macOS 0.26.3. `src/subclass.rs` diambil dari 0.27.3, yang mencakup [perbaikan teardown KVO](https://github.com/AccessKit/accesskit/pull/835). GPUI 0.3.0 memakai seri 0.26. Tanpa perbaikan ini, teardown adapter dapat menghapus subclass KVO yang masih dipakai AppKit untuk mengamati `nextResponder` pada Mac dengan Touch Bar.
