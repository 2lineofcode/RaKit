# Roadmap

The native application is the reference for RaKit behavior. The feature port is complete. The [feature inventory](features.md) tracks which workflows still need verification through the running app. A passing unit test alone does not close a workflow.

## Remaining work

1. **Validate everyday workflows.** Start with text input across RaKit, Shell (PS1), and Shell (Raw), including CJK input methods and Option as Meta. Check Quake activation, notifications, CLI agent interactions, and restoring sessions. Exercise Linux desktop features separately on X11 and Wayland.
2. **Verify external integrations.** Verify [external agent sessions](data.md#external-agent-sessions) during real turns, including permission requests, desktop notifications and source application focus on macOS and X11. Test saved and manually entered SSH connections beyond loopback, including password prompts, MFA, ProxyJump, and SFTP. Check Docker CLI discovery from a desktop launch, including Kiri on macOS, and exercise Docker Manager against a local daemon. Verify PostgreSQL against a live server and AI features with configured providers. Use isolated profiles and authorized test accounts.
3. **Resolve known limitations.** Track gaps in the [feature inventory](features.md). Record accepted trade-offs in the [decision log](decisions.md). Continue moving local controls to the [shared design system](design.md) as their screens change.
4. **Establish release baselines.** Run the [benchmark protocol](benchmark.md) on macOS. The Linux pilots cover selected interactions and leave memory recovery, frame pacing, and other release checks open.
5. **Prepare distribution.** Check the [Linux and macOS jobs](../.github/workflows/check.yml) on GitHub and confirm that [private vulnerability reporting](../SECURITY.md) is enabled. The build scripts produce a macOS disk image and a Linux Debian package. Verify both packages include [license notices](../scripts/notices) and pair every release with its matching source revision under [D65](decisions.md#d65-publish-rakit-under-agpl-30-only). macOS uses ad hoc signing. Developer ID signing and notarization remain open.
