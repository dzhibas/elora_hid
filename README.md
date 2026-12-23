# Elora HID interface 

Application to collect data and push it through USB to Elora split keyboard: stock prices with the change of the day, and the input language currently chosen in macOS

On host machine which has keyboard connected:
1. install rust -> https://www.rust-lang.org/tools/install
2. clone project
3. run `$ cargo run`

On keyboard to get it running, flash with custom firmware (fork of vial-qmk elora_raw_hid branch):

- receiving through raw hid https://github.com/dzhibas/vial-qmk/blob/elora_raw_hid/keyboards/splitkb/elora/rev1/rev1.c#L225-L241
- drawing it https://github.com/dzhibas/vial-qmk/blob/elora_raw_hid/keyboards/splitkb/elora/rev1/rev1.c#L310-L314

Working example:
![photo_2024-01-06 15 24 59](https://github.com/dzhibas/elora_hid/assets/400147/76730131-bc92-4ff5-8355-1202390ee4f3)
