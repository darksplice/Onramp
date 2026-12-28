# Onramp

HPE Aruba Onboard without the bloat and tracking

## Install

Download the file for your system from the [newest release](https://github.com/darksplice/Onramp/releases/latest) first.

### Linux

Works on Fedora, Arch, Ubuntu 22.04 or newer, and other distros that use NetworkManager.

```bash
chmod +x onramp-linux-x86_64 && ./onramp-linux-x86_64
```

### Windows 10 and 11

Open `onramp-windows-x86_64.exe`. Windows may warn you that it doesn't know the publisher, because Onramp isn't signed. Click **More info**, then **Run anyway**. The first time you add a network it'll also ask if you trust that network's certificate, so choose Yes or the wifi won't work. Removing the network takes that trust away again. Windows 11 may also ask for your location, because it treats wifi names as one. Onramp only uses it to show which network you're on, and works without it.

### macOS 12 or newer

Unzip `Onramp-macos.zip` and move Onramp to Applications, then right-click it and choose Open. On macOS 15 or newer that gets blocked, so go to System Settings, then Privacy & Security, and choose Open Anyway. You also have to approve every wifi profile in System Settings. That's why Onramp can't renew by itself on a Mac: it reminds you to click Renew and approve the new profile.

## Add a network

1. Copy the wifi sign-in link from your school or company.
2. In Onramp, click **Add network**, then **Open sign-in page**.
3. Sign in. If the page asks, say you already have the app and let it open Onramp.
4. Click **Continue**. If it shows your school or company and your account, click **Set up wifi**.

You can add as many networks as you want. **Share** gives you a link for other people at the same place, and they sign in with their own account.

## In the terminal

Everything in the window also works as a command. Open Onramp once first, so it can put itself in place.

```bash
onramp add "https://the-link-from-your-school"
```

That opens your browser to sign in, then asks in the terminal before it sets anything up. `onramp list` shows your networks, and `onramp help` shows the rest. If Linux can't find the command, use `~/.local/bin/onramp`.

On a Mac the command is `/Applications/Onramp.app/Contents/MacOS/onramp`, and if you turned the icon off, the window asks instead. On Windows it's `%LOCALAPPDATA%\Programs\Onramp\onramp.exe`, and adding a network still happens in the window there.

## Privacy

- Onramp doesn't send usage reports.
- It never sends your computer's name, model, system version, MAC address or ID.
- The certificate is still tied to your account, and whoever runs the wifi can still see your traffic. Unless using a VPN!
