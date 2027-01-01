# First steps

## From zero to the first picture
1. In **Inputs**, choose what each one is: a capture device, a video, an image, a PDF, a network camera… and press **Apply**.
2. In **Outputs**, check the format and choose what is seen on each monitor. The audience's usually carries **Program**.
3. In **Sound**, tick at the bottom where it goes out. By default it does not go out anywhere.
4. In **Mixer**, press an input on the **PVW** row and then **CUT** or **AUTO**.

Everything is saved by itself and comes back the same when you start again.

## Program and preview
- **Program** (PGM, in red) is what the audience sees.
- **Preview** (PVW, in green) is what comes next: it is prepared without anyone seeing it.
- When you make the change they swap: what was in preview goes out, and what was in program stays in preview.

## Closing the program
If something is on air when you close the window, you are asked what to do:
- **Leave it running:** the outputs stay on. When you open PixelSwitch 4K again you are back in control.
- **Turn everything off:** the outputs, the recording and the stream are closed.

An output can also be closed from its own monitor, with **Alt+F4**.

# Mixer

## Changing the picture
- **PVW row:** prepares the input in preview. Clicking on it in the multiview also works.
- **PGM row:** puts it on air at once, without going through preview.
- **CUT:** an instant change.
- **AUTO:** a change with the chosen transition and the length shown next to it.
- **T-bar:** the same transition, by hand. It works in both directions.

## Transitions
**Mix**, **Horizontal wipe**, **Vertical wipe**, **Circle** and **Dip to black**. The length goes from 0 to 10 seconds: drag the number, or click and type it.

## Fade to black
Takes the whole program to black, with PiP, titles and logo, and turns off the sound of the channels that follow the video. Press it again to return.

## Keys
- **1** to **8**: that input, to preview.
- **Shift + 1** to **8**: that input, to program.
- **Space**: CUT.
- **Enter**: AUTO.
- **Page Down** and **Page Up**: next and previous page of the PDF. It is what presentation remotes send.
- **F1**: this help, from any page. **F1** again, to go back.

The mixing keys only work on the **Mixer** page.

## The bar at the top
It is seen from every page:
- **PiP and chroma** and **Titles** have a red dot if something of theirs is on air, and a green one if it is only in preview.
- **Inputs** has an amber dot if any of them has lost its signal.
- **REC** and **LIVE** appear when recording and streaming, with the time elapsed. In amber: it is not running yet, or it is retrying. A click takes you to **Record and stream**.
- On the right, the main sound and the frames per second. If any are lost, it says so in amber.

## The tabs below
**PiP**, **Titles and logo**, **Presets**, **AUX** and **PDF** keep at hand what is used live. A red dot warns that something there is on air; a green one, that it is only in preview.

## Auxiliaries (AUX)
They are eight signals apart from the program. In the **AUX** tab below you choose what each one carries: a camera, the laptop, the program…

## Sending to Teams with the AUX buttons
The eight **AUX** buttons above PGM choose which of those signals goes out to another computer, for example the video call PC. The one going out is in red, and it changes at once without touching the program.
1. In the **AUX** tab, choose what each one carries.
2. In **Outputs**, set **AUX (buttons)** on the monitor or card that goes to the other computer, or tick it in NDI.
3. In the **Mixer**, press **AUX 1** to **AUX 8**. Rest the mouse on the **AUX** label to see where it goes out.

The sound does not change with them. Presets can change what each one carries, but not which one is pressed.

## An AUX always on the same output
For a stage monitor, a side screen or a room next door: in **Outputs**, choose **AUX 1**, **AUX 2**… instead of **AUX (buttons)**. That way the buttons do not affect it.

# PiP and chroma

## One picture inside another
There are two boxes, **PiP 1** and **PiP 2**, and each one carries whichever input you want. They are placed in the **PiP** tab.
1. Choose **PiP 1** or **PiP 2**. If it is empty, press the input that goes inside.
2. Drag the box to move it, and its corner to resize it. Or use the **Position** buttons.
3. With **Put on air** it comes in, and it stays even if the program changes.

While you adjust it, it is seen in the preview. If it is already on air, the changes are seen in program too.

## Swapping the PiP and the program
In the **Mixer**, **PiP** tab, **Swap** puts what is in the PiP full screen, and what was in program into the PiP. For example, to give the close-up to the speaker when they stop turning PDF pages. Press it again and it goes back as it was.

Both pictures fade at the same time, and take as long as **AUTO**: the time is chosen in the **Mixer**, next to the transitions. With 0 s, the change is instant. If you press it again halfway, it turns back from where it is.

The box keeps its position, its size and its crop. The PiP has to be on air and without chroma key, and there cannot be a transition halfway.

## Taking off or deleting a PiP
- **Taking it off air:** the same button that put it on. It stays ready for next time.
- **Delete PiP:** at the very bottom of its controls. It leaves it empty, with no input or settings. If it is on air, it goes out with its fade.

## Two people side by side
Put one in each PiP, press **Half** on both and place one on the left and the other on the right.

## Shape, border and fade
**Square** and **Portrait** crop the sides. In **Crop, border and fade** each side is cropped separately. The fade is how long it takes to come in and go out.

## Chroma key: removing the green or blue background
1. In the **PiP** tab, put the input with the colored backdrop in a PiP.
2. In the **Chroma** tab, press **Remove background**: it finds the color by itself. If it gets it wrong, press **Eyedropper** and click on the backdrop.
3. With **Full screen**, the person goes over whatever is in program.

If it needs fine-tuning:
- **Remove:** raise it if some background is left; lower it if part of the person disappears.
- **Soft:** how gradual the edge is, for hair.
- **Clean:** removes the backdrop's reflection on the person.

A smooth backdrop, evenly lit and away from the person, saves almost all the adjustments.

# Titles

## Preparing the list
With **Add** they are typed one by one. With **Paste a list…** they all come in at once from a spreadsheet, an email or the event program: one per line, with the name and the position separated by a tab, semicolon, dash or comma. There is room for 200.

## Putting them on air
**On air** on each line, or in the **Titles and logo** tab of **Mixer**. If there is already another one, it goes out and the next one comes in.

**Preview** shows it only in the preview. Changing the list does not touch the one on air: to correct it, change it and press **On air** again.

## Look
It applies to all of them: position, colors, size, background opacity and fade. The changes are also seen in the title that is on air.

## Logo
It is an image, best a PNG with no background. Find it with **Choose…**, and then place it in a corner.

# Presets

## Saving
Type a name and press **Save the mixer as it is**. It saves inputs, sound, PiP, titles, logo, auxiliaries and what is in program. There is room for 50.

They do not include the monitors, the format, the NDI outputs, the recording or the stream.

## Recalling
- **Load all:** leaves the mixer as it was, at once. To prepare an event. If the mixer is in use, it asks first.
- **Scene only:** changes program, PiP, logo and auxiliaries, with the saved transition. For live use: it does not touch inputs, sound or titles.

In **Mixer**, the **Presets** tab has a button for the first ones, which load only the scene.

## Images, videos and PDFs
It saves where they are, not a copy. For a PDF, also its page. If the file is moved or the USB stick is removed, that input will not be seen.

# Inputs

## What each one can be
- **Capture:** any device compatible with Linux, webcams and DeckLink cards. If you have just plugged it in, press **Look for capture devices**.
- **Video:** a file, which plays in a loop.
- **Image:** PNG, JPG, WebP or BMP.
- **PDF:** a document or a presentation, page by page.
- **Network:** a camera or a computer that streams, with its full address: rtsp://, srt://, http://…
- **NDI®:** a source on the local network. Its library has to be installed: see **NDI and DeckLink**.
- **Color**, **Bars** and **Motion:** for backgrounds and tests.

The changes are not made until you press **Apply**.

## Choosing images, videos and PDFs
**Image, video or PDF…** shows the files with their thumbnails, the newest first, and the USB sticks at the very top.

## Turning the pages of a PDF
- In **Mixer**, in the **PDF** tab below: **Previous**, **Next**, or a click on the number to type the page.
- With **Page Down** and **Page Up**, or with a presentation remote connected to this computer.
- With a Stream Deck key or a MIDI button: in **Controllers**, choose **PDF: next page** and **PDF: previous page**.

If there are several PDFs, the keys and the controllers turn the one in program; if not, the one in a PiP on air; if not, the one in preview.

The page changes instantly, also on air. For a smooth change, put the same PDF in two inputs and alternate between them.

A PowerPoint or LibreOffice presentation works if saved as a PDF, without its animations. If it has a password, save a copy without it. If another version of the file is saved, it is seen when the page is turned.

## No signal
The input goes black with “NO SIGNAL” and retries by itself: there is nothing to do when you plug it in again. The reason is shown at the end of its line.

# Sound

## When each channel is heard
- **VIDEO:** when its input is on air, and it fades with it. Also if it comes in with a PiP.
- **ALWAYS:** it does not depend on the picture.
- **OFF:** silent.

**EXT 1** and **EXT 2** have no picture: they are for a mic or the room's sound desk.

## Where it comes from
It is chosen at the very bottom of each channel. **Own** is the one that comes with the picture, in videos, network and NDI. Many capture devices give the sound as a separate device: if it is not heard, choose it there.

## Levels and delay
- A double-click on a fader sets it to 0 dB.
- The delay, up to 1000 ms, makes the voice match a camera that arrives late.
- There is a limiter at the output, but it is best not to reach the red.

## Where it goes out
Tick one or more devices at the bottom. An HDMI monitor's sound is one more device. NDI outputs, the recording and the stream always carry the main sound, without ticking anything.

If a device is disconnected, it comes back by itself when plugged in: it does not switch to another one.

# Outputs

## Monitors
Each monitor is filled with the chosen signal: program, preview, multiview, an auxiliary or an input. **Free** leaves it for the desktop. They can be connected and disconnected while running.

Leave free the monitor you control the mixer from.

## Mixer format
The size and frames per second at which everything is mixed. Whatever comes in with another format is converted. In Europe the usual one is 1920×1080 at 50.

- Choose it before you start: changing it restarts the inputs and a cut is seen.
- It cannot be changed while recording or streaming.
- If a monitor shows the warning “does not match the mixer's rate”, set the same rate on both: in the computer's display settings or here.

## NDI outputs
Tick the signals you want to send. The other computers see them as “PixelSwitch Programa”, “PixelSwitch AUX 1”… These names are the same in every language, so that whoever receives them does not lose them.

# Controllers

## Stream Deck
When you plug it in, its keys are already assigned, with the program in red and the preview in green. **More** goes to the next ones. To change one, press it on the screen and choose what it does.

On the Stream Deck +, the dials are volumes, and pressing them mutes them.

If it does not appear, unplug it and plug it in again, and close any other program that uses it.

## MIDI
1. Choose what it has to do.
2. Press **Learn**.
3. Touch the button or move the fader.

The Korg nanoKONTROL2 has a layout ready to use.

## If a fader does not respond
A volume fader does nothing until it passes through the current level, and the T-bar until it touches one end. It is on purpose, so that nothing jumps.

Recording and streaming need the key to be held for a second.

# Record and stream

## Recording
**RECORD** saves the program with its sound in MP4. It goes to the videos folder, inside PixelSwitch, or to the one chosen in **Choose folder…**, where you can also create a new one.

- Check that the meter at the top right is moving: if it is not, there is no sound to record.
- If the power goes out, only the last few seconds are lost.
- With less than 500 MB free, the recording closes by itself.
- To record to a USB stick, exFAT is best: in FAT32 no file can be larger than 4 GB.

## Streaming to YouTube, Twitch or Facebook
1. Press the name of the service: it fills in the server.
2. Paste into **Key** the one the service gives you for that stream.
3. Press **Save** and then **STREAM**.

Any other RTMP or SRT server also works, with its address. If it drops, it reconnects by itself. It asks before stopping.

## Quality
For streaming, between 4000 and 6000 kb/s is usual for 1080p. The connection's upload speed has to be quite a bit higher, and a cable is better than Wi-Fi.

If you see “frames dropped”, the computer, the disk or the network cannot keep up: lower the quality.

# NDI and DeckLink

## Installing NDI®
It is a free library that cannot be included. Download the NDI SDK for Linux from ndi.video, extract it and, in that folder, open a terminal:
```
sudo cp -P "NDI SDK for Linux/lib/x86_64-linux-gnu/"libndi.so* /usr/local/lib/ && sudo ldconfig
sudo systemctl enable --now avahi-daemon
```
Then turn the mixer off and open it again.

A wired gigabit network is needed: each 1080p50 signal takes more than 100 Mb/s. If the sources do not appear, check that the firewall lets through UDP port 5353 and the NDI ones, from 5960 up.

NDI® is a registered trademark of Vizrt NDI AB.

## DeckLink and UltraStudio cards
They need their driver, **Desktop Video**, free on the Blackmagic Design support page.
1. Install it and restart the computer.
2. Check with its own program that the card appears and its firmware is up to date.
3. If the mixer was still running, turn it off and open it again.

The inputs appear in **Inputs**, under **Capture**. The outputs, in **Outputs**, below the monitors. A connector can only be used once.

# If something goes wrong

## Nothing is seen on the audience's monitor
1. In **Outputs**, check that it has **Program** and does not say “disconnected”.
2. In **Mixer**, check that **FADE TO BLACK** is not on.
3. Check that the input in program is not empty or showing “NO SIGNAL”.

## There is no sound
1. In **Sound**, check that an output device is ticked and that **MUTE** is off.
2. Webcams and images have no sound. For a mic, choose it in **EXT 1** and set it to **ON**.
3. If the channel's meter does not move, no sound is reaching it: choose another device at the very bottom of the channel.
4. If it moves but is not heard, it may be set to **VIDEO** with its input off air, or to **OFF**.

## The capture device does not appear
Press **Look for capture devices**. If it is still missing, try another USB port, preferably USB 3, and close any programs that may be using it.

## It stutters
At the top right are the frames per second and those lost in the last minute; hover over them to see the total. If they turn orange, the computer cannot keep up: lower the mixer format, or remove inputs you do not use.

## A video or a camera does not open
On Fedora, H.264 and H.265 ones may need the RPM Fusion codecs.

## Turning the mixer off when there is no window
Right-click its icon in the applications menu, or in a terminal:
```
pixelswitch off
```

## The log
It keeps what the engine has done, useful when asking for help. It is written in Spanish. The one from the previous time is next to it, in motor.log.anterior. Between the two they stay under about 20 MB.
```
~/.local/state/pixelswitch/motor.log
```
