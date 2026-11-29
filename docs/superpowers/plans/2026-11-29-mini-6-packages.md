# Mini 6: packages - Implementation Plan

> **For agentic workers:** execute inline with superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** one .deb and one Windows installer; install, open, add a device.

**Spec:** `docs/superpowers/specs/2026-11-29-lunaris-mini-design.md`, "Cài đặt".

## Global Constraints

- One package for agent and window. Without Qt (a server) the agent works alone.
- Linux: starts at login of any desktop, no second step. Windows: the service.
- Windows firewall: profiles private and domain, TCP 6868 and UDP 6869-6888 only.
- Nothing is published: the workflow builds by hand and signs nothing until there is a key.

### Tasks

- [x] 1 .deb, installed and started in a clean Ubuntu 24.04 container. [x] 2 NSIS installer, workflow. [x] 3 README, notices, skills. [x] 4 full security review.
