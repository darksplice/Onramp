# Onramp

HPE Aruba Onboard without the bloat and tracking

Onramp gets you on school or work wifi that uses a certificate, and it renews the certificate so you don't have to. It replaces HPE's Onboard app. HPE's Linux version keeps a root service running all the time and reports your laptop model and machine ID, but Onramp doesn't do either.

Onramp is unofficial. HPE and Aruba didn't make it and don't endorse it. The Linux version has been used on real wifi, but the Windows and macOS versions haven't yet.

## Install

Download the file for your system from the [newest release](https://github.com/darksplice/Onramp/releases/latest) first.

### Linux

Works on Fedora, Arch, Ubuntu 22.04 or newer, and other distros that use NetworkManager.

```bash
chmod +x onramp-linux-x86_64 && ./onramp-linux-x86_64
```

### Windows 10 and 11

Open `onramp-windows-x86_64.exe`. Windows may warn you that it doesn't know the publisher. The first time you add a network it'll also ask if you trust that network's certificate, so choose Yes or the wifi won't work. Removing the network takes that trust away again. Windows 11 may also ask for your location, because it treats wifi names as one. Onramp only uses it to show which network you're on, and works without it.

### macOS 12 or newer

Unzip `Onramp-macos.zip` and move Onramp to Applications, then right-click it and choose Open. On macOS 15 or newer that gets blocked, so go to System Settings, then Privacy & Security, and choose Open Anyway. You also have to approve every wifi profile in System Settings. That's why Onramp can't renew by itself on a Mac: it reminds you to click Renew and approve the new profile.

## Add a network

1. Copy the wifi sign-in link from your school or company.
2. In Onramp, click **Add network**, then **Open sign-in page**.
3. Sign in. If the page asks, say you already have the app and let it open Onramp.
4. Click **Continue**. If it shows your school or company and your account, click **Set up wifi**.

You can add as many networks as you want. **Share** gives you a link for other people at the same place, and they sign in with their own account.

## Privacy

- Onramp doesn't send usage reports. The server gives it an address for them, but Onramp ignores it.
- It never sends your computer's name, model, system version, MAC address or ID.
- It only talks to your network's sign-in servers and this project's release page, which is where it looks for updates. You can turn updates off in Settings.
- The certificate is still tied to your account, and whoever runs the wifi can still see your traffic. So follow their rules.
