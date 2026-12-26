# Use phones and tablets as cameras

This is the first part of the multicamera work: trusting the PC, pairing, and a test of what each device can really record (CAM-01, CAM-02 and CAM-03). It runs as its own small program, `logiccut-camera-test`. It is not part of the Studio window yet.

**No phone or tablet has been tried.** Everything under “What has been tested” ran on one PC with Edge and its fake camera. The steps for real devices are at the end.

## Start it

Open `crates/camera-link/Start camera test.cmd`. If the program is not built yet, or its source has changed, the script first builds it from files already on the PC. A page opens in your browser. Keep the small window open while you test.

You need `ffmpeg` and `ffprobe` on the PC. The program checks recordings with them, so sharing starts only when both work.

1. Choose the network your phones are on.
2. Choose **Start sharing**. Windows may now ask about the firewall.
3. Follow the two codes on the page: **Trust this PC**, then **Pair**. The page moves on only when you choose **They match**.

**Stop sharing** and closing the small window cut off phones at once. If you only close the page, the program ends within about a minute, once no device is recording or sending.

If no page opens, copy the address from the small window into a browser on this PC.

### The firewall question

Windows may ask whether `logiccut-camera-test` can be reached from other devices. The program does not answer for you or change the firewall.

- Phones can connect only if you allow the kind of network you are on, **Private** or **Public**. Windows 11 marks a new network as Public. To see yours, open Settings, Network & internet, then the properties of your connection.
- Allow **Public** only if your own network is marked Public.
- If you cancel, Windows blocks phones and may not ask again. Change it in Windows Security, Firewall & network protection, Allow an app through firewall. You can remove the permission in the same place.

## How it works

### Three small servers

| Address | Who can reach it | What it offers |
| --- | --- | --- |
| `http://127.0.0.1`, random port | This PC, with a new key at each start | The PC page |
| `http://<PC address>:4480` | The chosen network, while sharing | The setup steps and the certificate, nothing else |
| `https://<PC address>:4443` | The chosen network, while sharing | The camera page |

They are separate from Studio’s own servers. The two network servers listen on the one address you chose, not on every adapter. They start when you choose Start sharing.

A paired device always gets a place. A caller that is not paired is cut off after 30 seconds, and gives way when all places are taken.

### When the network changes

- **The connection drops.** The PC stops listening and waits. Sharing continues by itself when the same address is back. The PC compares only the address, and another network can give it the same one. Choose **Stop sharing** before you take the PC elsewhere.
- **The PC gets another address.** Sharing stops, because this could be another network, such as a cafe’s. Choose **Start sharing** again if you trust the network. Phones that know the PC by its name then go on by themselves.
- **A phone that knows only the old address** cannot find the PC again and must be paired again. If its page still shows a recording, choose **Save a copy** there before you close it. If you closed it already, the recording is still on the phone. Give the PC its old address back, for example in the router, and open that page again.

### The certificate

Browsers open a camera only on a trusted page, so each device must trust a certificate made on your PC. It is made for this installation and is never shared between PCs.

- It is limited to one name (your PC’s name ending in `.local`) and the private address ranges `10.x`, `172.16–31.x` and `192.168.x`. It cannot stand in for a website or a public address.
- The limits are written twice, in the certificate the phone trusts and in the one that signs for the PC. Reading public source code suggests that Chrome on Android ignores limits that are only in the first. This needs proof on a phone.
- The key of the trusted certificate is destroyed as soon as it has signed once. The signing key is kept in `%LOCALAPPDATA%\LogicCut Camera Test`, encrypted by Windows for your user account.
- The trusted certificate lasts two years. The server certificate lasts 30 days, exists only in memory, and is made again each time sharing starts. Phones do not have to trust anything new for that, also not at a new address.
- The PC shows a short label and the SHA-256 fingerprint. Compare the fingerprint on the phone. The setup page uses plain HTTP, so this comparison is what proves that you got the right file. The PC goes on to pairing only when you choose **They match**, and the phone keeps showing the step.
- If you rename the PC, choose **Start over with a new one** and set up each phone again.

### Pairing

A pairing code has eight characters, works once and lasts five minutes. Ten wrong tries from one device block it for a minute. The code is in the part of the address that browsers do not send to servers. You can also type the address and the code.

A paired device gets a long random secret in a cookie that scripts cannot read. The PC stores only its hash. The device reconnects by itself. It is forgotten after 180 days without use, and **Remove this device** cuts it off at once, even during a transfer. An unpaired device can open the camera page and try a code, and nothing more.

If the phone can find the PC by its name, the page moves to that name before pairing. The name stays the same when the address changes. If the phone can only use the address, a changed address means pairing again. The report says which one was used.

### The test

The device test takes about two minutes:

1. It asks for five picture sizes and rates, and measures the pictures that arrive.
2. It tries focus, exposure, white balance, light and zoom where the browser offers them, and reads each one back.
3. It records a moment in each format the browser claims to support.
4. It records 30 seconds at the largest size that arrived, near 30 frames a second, with sound processing turned off where the browser allows it. A smaller live picture plays on the PC at the same time.
5. Pieces of at most 8 MB are saved on the device, each with a SHA-256 checksum, before anything is sent.
6. It sends the pieces. After a break or a reload it sends only the missing ones. The PC checks every piece.
7. The PC joins the pieces, plays the whole file, and measures it from start to end. It also looks for black, still and silent stretches. Then it plays a copy with the end removed. This can take a minute or more for a 4K recording.

The copy on the device stays until you remove it. **Save a copy** puts everything that is still on the device in its own downloads, without the PC. If a piece was lost on the device, the PC can use only the pieces before it, and the copy also holds the ones after it. If the browser cannot read some pieces at the moment, the page says how many. Reload it before you save a copy or remove anything. Before anything is removed, the device asks the PC whether it has exactly the same pieces.

If the PC refuses a recording, choose **Leave it here** to go on with a new test. The recording stays on the device with **Save a copy**, and the page tries to send it again the next time you open it.

Only one tab on a device can use the camera page. A second one waits and says so.

If the PC removes a device while it records, the recording goes on and is kept. Pair again to send it.

### The report

Results are in `%LOCALAPPDATA%\LogicCut Camera Test\Results`, one folder for each test, with the recording, `Report.txt` and `report.json`. If you move or delete a recording there, the device no longer says that the PC has it.

The first line says whether the recording is complete. The device shows the same answer.

- **Yes:** less than a second of picture or sound is missing in all, and the device noticed no pause. This is about lost time. Single lost pictures show only under Frame rate and Frame timing.
- **No:** picture or sound is missing for a second or more. Many short breaks are added up. It is also “No” if the file is shorter than the test, if pieces are missing, if pictures cannot be played, or if there is no sound.
- **Not sure:** less than a second is missing in the file, but something may not have been recorded. Either the device noticed a pause or a hidden page, or the picture is black or still, or the sound is silent, for a second or more in all. A phone can go on writing black pictures and silence while its camera is paused. A scene without movement or a muted microphone looks the same to the PC, so play the file.

Up to three lost pictures in a row, and black, still or silent stretches under 0.6 seconds, are not counted.

“Measured in the recording” comes only from the file. Only the first line also uses what the device noticed. The size of every picture is read, not only the first, and a change is marked as a problem on its own line. What was asked for is on its own line and marked as asked for. What the browser says about itself is in a separate part.

## Assumptions

- The PC and the devices are on the same private IPv4 network and can reach each other.
- The person can install a certificate on the device. Managed devices may not allow it.
- You record with the page open and the screen on.
- An address in a private range can also belong to a device on another private network. The certificate’s limits allow the whole range.

## Not supported

- IPv6, guest networks that keep devices apart, a VPN on the phone, and use over the internet.
- Recording with the screen locked or the page in the background. The report should then say “No” or “Not sure”. No phone has shown this yet.
- Several cameras started together, long recordings, clock matching and import into a project. Those are later parts.
- Blackmagic Camera. Its documents describe no way for another program to control the phone app.
- A guarantee that the browser keeps a recording. Safari can delete a page’s files after seven days of browser use without a visit. Send recordings soon.

## Remove the certificate

- **iPhone and iPad:** Settings, General, VPN & Device Management. Choose LogicCut cameras, then Remove Profile.
- **Android:** search Settings for “Trusted credentials” or “View security certificates”. Open User, choose LogicCut cameras, then Remove. While it is installed, Android can keep showing “Network may be monitored”.

On the PC, **Certificate, Start over with a new one** makes the old certificate useless. Still remove it from the phones. To remove everything from the PC, close the program and delete `%LOCALAPPDATA%\LogicCut Camera Test`. This also deletes the results.

## What has been tested

Automated, on one Windows PC, on 127.0.0.1 only:

- **Certificates:** rustls-webpki, OpenSSL and the Windows chain engine each accept the PC’s name and address, and refuse other names, public addresses and IPv6. Each was handed the certificate for that check only. Nothing was installed. Moving to a new address under the same trust is covered.
- **Pairing and sending:** expired, reused and guessed codes, unpaired and removed devices, requests from other pages, interrupted, repeated, changed, damaged, oversized and malformed uploads, and a restart of the PC program.
- **Keeping:** a part is never taken for the whole, a piece that goes bad on the PC is asked for again, two recordings never share a folder, and a recording that left the results folder is not called safe.
- **The report:** films with one known fault each, such as a hole, many short breaks, black, still or silent stretches, a changing size, a missing end, or sound that stops. None of those that lack something is called complete. Whole films are, also one whose times are rounded.
- **A nearly full PC and missing tools:** with a made-up amount of free space, pieces that arrive together never use the last 3 GB, and nothing that arrived is lost. Sharing does not start without FFmpeg.
- **Strangers on the network:** they cannot change the PC page, take every place, or stop the right code from working.
- **The network:** with a made-up list of networks, sharing waits for its own network and never moves to another address by itself.
- **A picture full of noise:** the same test at about 140 Mbps. A 30-second recording of 520 MB survived a cut line and a reload, and arrived whole. This was an earlier build. Pieces came as much as 4.9 s apart at that rate, which is how much a sudden stop could lose.
- **Breaks in Edge with a fake camera:** a camera and microphone that are paused, with and without a word from the browser, a second tab, removal during recording, a full device, a camera that stops, a piece or the list of pieces that is lost on the device, pieces that the browser cannot read for a moment, a piece that goes bad on the PC, a recording moved out of the results folder, and a PC whose address changed. A recording without a break is called whole.
- **The whole test in Edge with a fake camera:** setup, live picture, recording, a cut line during sending, a reload, a page closed during recording, removal and pairing again. Edge refused the page without the certificate. For the rest, Edge was told to accept this one signing key, because a browser cannot be given an authority without installing it. Each connection first passed a separate OpenSSL check.

Simulated: the camera, the phone screens and the lost connection. Not tried: any real device, Safari, Chrome on Android, Wi-Fi, the firewall question, `.local` names and the real certificate steps.

Run the tests:

```
cd crates/camera-link
cargo test --offline --locked -j 3 -- --test-threads=2
cargo build --offline --locked -j 3
python ../../scripts/verify_camera_link.py --exe target/debug/logiccut-camera-test.exe --out <new empty folder>
python ../../scripts/verify_camera_breaks.py --exe target/debug/logiccut-camera-test.exe --out <another new empty folder>
```

The pages are built into the program. `Start camera test.cmd` builds it again when its code or its pages changed, so an old program is never tested by mistake.

## Test on real devices

Do this for one device at a time. Plug it in, and note the exact model and system version.

1. On the PC, open `Start camera test.cmd`, check the network and choose **Start sharing**. Your own network is listed first. It is called Ethernet if the PC is on a cable, which is fine when the phones use the Wi-Fi of the same router. The entries marked “probably not this one” are not it. Answer the firewall question.
2. On the phone, scan code 1 with the camera app. Use Safari on iPhone and iPad, Chrome on Android. Not a private tab: it keeps nothing. The browser can call this setup page “Not secure”, because it is plain HTTP. The camera page must open without a warning.
3. Follow the steps on the phone page.
   - **iPhone and iPad:** Download certificate, Allow. Within 8 minutes open Settings, Profile Downloaded. Open More Details and compare the SHA-256 fingerprint with the PC. If it differs, stop. Install. Then Settings, General, About, Certificate Trust Settings, and turn on LogicCut cameras. Do this at home or at work. Elsewhere, or if Stolen Device Protection is set to Always, you have to turn that protection off first, and Apple can make you wait an hour for that. Turn it on again afterwards. Lockdown Mode blocks the setup.
   - **Android:** Download certificate. Search Settings for “CA certificate”. On Galaxy phones it is probably under Security and privacy, More security settings, Install from phone storage; this path is not confirmed. Choose CA certificate, Install anyway, then `logiccut-cameras.crt`. Compare the SHA-256 fingerprint under User certificates. If it differs, remove the certificate. A screen lock may be required.
   - If the device shows no SHA-256 fingerprint, write that down and do not use that download. Remove it if it is installed. On the PC, open **Certificate**, choose **Save the certificate file**, and bring that file to the device in a way you trust, such as a cable or your own cloud storage.
4. On the PC, choose **They match**. It then shows code 2. Scan it, enter a name and choose **Pair**.
5. The PC asks for the exact model and system version. Type them before the first test.
6. Choose **Open the camera** and allow the camera and microphone. Check that the picture also plays on the PC.
7. Hold the device sideways, point it at something that moves, and choose **Start test**. Keep the page open until it says Test finished. Read the first line of the report. Expect “Yes”. At “No” or “Not sure” it says why; then play the file in the results folder. Also read Frame rate and Frame timing, because “Yes” does not count single lost pictures.
8. Repeat with these breaks, one at a time:
   - Turn Wi-Fi off for ten seconds during sending. The rest must arrive by itself.
   - Reload the page during sending. The rest must arrive by itself.
   - Lock the screen, or switch apps, at about 15 seconds of recording. Wait a few seconds, then open the page again. Expect “No” or “Not sure”, never “Yes”. Play the file and write down what it holds for that time: nothing, black, a still picture, or the real picture. What each phone does is not known yet.
   - Open a second tab during a recording: on the PC choose **Add a phone or tablet**, then **2. Pair**, and scan that code. The second tab must wait and say so. Scanning leaves the first tab, so expect “No” or “Not sure” here too.
9. Change the PC’s address if you can. Sharing must stop and ask. Choose **Start sharing** again, and check that the phone connects without a new certificate.
10. Choose **Save a copy** once on each device, and check that the file plays there.
11. Remove the certificate from the device if you do not plan to continue.

Keep the results folder. Write down any step whose words differ from the phone’s menus.
