# ACpalius User Guide

**English** · [Türkçe](Ana-Sayfa)

ACpalius is an open-source web hosting control panel written in Rust that you run on your own server. PHP, WordPress, static and reverse-proxy sites are managed from one screen. Every site runs isolated: its own user, its own PHP service, its own resource limits.

## Start here

1. [Installation](Installation)
2. [First steps](First-Steps)
3. [Creating and managing sites](Sites)

## Who can do what

| Role | Access |
|---|---|
| **Admin** | Everything: server settings, users, all sites |
| **Site manager** | Only the sites assigned to them; new sites up to their limit |
| **Custom roles** | A site manager plus "view all sites" or "manage all sites" |

## The screen

- **Side menu:** Dashboard, Sites and Server (Server health, Components, Databases, Backups, Isolation) and Management (Users, Security, Events, Tools, Settings). The installed version and the updates icon (with a waiting version) are at the bottom.
- **Search:** finds any page, setting or help sentence. Shortcut: **Ctrl+K** (⌘K on a Mac).
- **User menu:** account settings, two-factor login, language (English/Turkish), log out.
- **Background tasks:** every change is queued as a task; the top of the page shows waiting / in progress / finished / failed.

## Help text
Longer explanations sit behind the **?** buttons.
