# Tailscale and Cloudflare Tunnel

Two pages under *Secure Access* in the menu. Both give the hub a secure `https://` address without opening a port on your router. Only administrators see them, and AI apps cannot use them.

| | Tailscale | Cloudflare Tunnel |
|---|---|---|
| You need | A free Tailscale account | A domain that uses Cloudflare |
| Address | `https://name.your-network.ts.net` | `https://hub.example.com`, on your own domain |
| Who can open it | Only your devices, or everyone with **Funnel** | Everyone |
| Other services at home | Reachable for your own devices | Each can get an address of its own |

**No domain? Use Tailscale Funnel.** It is all you need for AI apps in the cloud, such as Claude and ChatGPT.

## What the hub can do where

- **Ubuntu, with the `.deb` package:** install, control, update and uninstall both programs.
- **Other Linux systems with the install script:** install Tailscale or cloudflared yourself. The hub controls them, but cannot update or remove what is not a package.
- **Docker, Windows, macOS:** the pages only explain what to do and link the maker's instructions. See [below](#docker-windows-and-macos).

An update from the dashboard replaces only the hub's program. If the page says that a part of the hub is missing, install the `.deb` package of the same version once. Your data stays.

## Tailscale with a public address

1. Open **Tailscale** and press **Install Tailscale**.
2. Press **Sign in with the browser**, open the page and sign in with the account of your other devices.
3. Under **Secure address**, turn on **Also on the internet (Tailscale Funnel)**. The first time, Tailscale asks you to allow this for your network: open the link, turn it on, and press the switch again.
4. Wait until the address shows *Works*. A new address can need some minutes.
5. Press **Use as the hub's public address**. AI apps then get this address.

Turn on two-factor sign-in in your account before you do this. Everyone who knows the address can open the sign-in page.

### The tabs

- **Devices:** everything in your network with owner, system, address, last seen, and whether the connection is direct. Search, filter, ping, and use a device as exit node.
- **Secure address:** private for your devices, or public with Funnel. Ports 443, 8443 and 10000.
- **This computer:** its name, exit node, shared local networks, DNS, blocking of incoming connections, Tailscale SSH, accounts, update and uninstall.
- **Account:** needs a key of your Tailscale account. Users, invitation keys, DNS and access rules. With the key you can also approve, rename, tag and remove devices, and approve the networks they share.
- **Health and log:** warnings, a check of the connection, and the log.

For the key, an [OAuth client](https://login.tailscale.com/admin/settings/oauth) is best. It does not expire, and you choose what it may do.

**Changes that could cut you off** ask you to confirm afterwards: another exit node, blocked incoming connections, networks of other devices, and Tailscale's DNS. Without an answer they go back after 60 seconds.

## Cloudflare Tunnel

1. Open **Cloudflare Tunnel** and press **Install cloudflared**.
2. [Create an API token](https://dash.cloudflare.com/profile/api-tokens) at Cloudflare with *Account, Cloudflare Tunnel, Edit* and *Zone, DNS, Edit* for your domain. Paste it.
3. Choose the name, for example `hub`, and your domain. Press **Make the tunnel**. A name that already leads somewhere else is replaced only after you agree.
4. When the address shows *Works*, press **Use as the hub's public address**.

**Add an address** gives another service at home a name on your domain, for example `http://192.168.1.10:5000` for a NAS. Everyone can then open it, so it needs a sign-in of its own.

**I already have a tunnel** takes the command that Cloudflare shows for a new connector. You then change its addresses at Cloudflare. A tunnel that you installed on the server by hand is left alone.

Cloudflare ends a request after about two minutes without an answer.

## Docker, Windows and macOS

Here you use Tailscale or cloudflared without the hub's help, on the computer itself and not in the container:

1. Install Tailscale and sign in. Then, in a terminal of that computer, `tailscale serve --bg 8030` gives the hub an `https` address for your own devices, and `tailscale funnel --bg 8030` one for everyone. With Cloudflare, let the tunnel lead to `http://localhost:8030`.
2. In the hub, open **Settings**, **Network** and enter the address as **Public address**.
3. Under **Reverse proxies to trust** enter `127.0.0.1/32` and `::1/128`. In Docker they usually come from the gateway of the container's network instead. `docker network inspect` shows its address. Without this step the hub cannot tell visitors apart, and its list of allowed addresses does not work for them.

## Good to know

- Visitors through both programs come from the hub's own computer. So that the hub sees their real addresses, it adds `127.0.0.1/32` and `::1/128` to *Reverse proxies to trust*. The list of allowed addresses then counts for them too. If you use that list, add `100.64.0.0/10` for your Tailscale devices.
- If the public address changes, AI apps that signed in through the old one may have to be connected again.
- The hub needs to listen on all addresses (`0.0.0.0`) or on `127.0.0.1`.
- Uninstalling the hub stops the tunnel it made. Tailscale stays.
- How it is protected: [SECURITY.md](../SECURITY.md#tailscale-and-cloudflare-tunnel).
