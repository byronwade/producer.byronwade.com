# Connected tools

Copies of the tool crates that Studio runs, with the SHA-256 of every file as it was copied on 2026-12-22 from the `media-tools` worktree. `media-transcript` and `media-captions` were copied on 2026-12-23, `media-textedit` on 2026-12-25. `media-color` and `media-voice` were connected on 2026-12-27 from the repository backup. `media-sync` was connected on 2026-12-28 from the repository backup. `media-steady` was connected on 2026-12-28 from the repository backup. `media-reframe` was connected on 2026-12-28 from the repository backup. `media-speakers` was connected on 2026-12-28 from the repository backup. `media-proxy` was connected on 2026-12-28 from the repository backup. `media-thumbs` was connected on 2026-12-28 from the repository backup. `media-interchange` was connected on 2026-12-28 from the repository backup. `media-music` was connected on 2026-12-28 from the repository backup. `media-library` was connected on 2026-12-28 from the repository backup. `media-check` was connected on 2026-12-28 from the repository backup. `media-assemble` was connected on 2026-12-28 from the repository backup. `media-notes` was connected on 2026-12-28 from the repository backup. `media-master` was connected on 2026-12-28 from the repository backup.
To refresh one, copy its whole folder again without `target`, run its tests and the checks in [CONNECTING.md](CONNECTING.md), then replace its table.
Do not edit a copy here. Change the source and copy it again.

| Studio tool | Program and preset | Tracker entry |
|---|---|---|
| Find cuts (`shots`) | `media-tools shots` | AI-10 |
| Check this file (`check`) | `media-tools qc` | AI-52 |
| Make versions (`versions`) | `media-deliver deliver` | AI-51 |
| Make captions, the words (`words`) | `media-transcript transcribe` | AI-07, AI-13 |
| Make captions, the lines | `media-captions captions-fit` | AI-30 |
| Cut the movie by its words | `media-textedit edit` | AI-18 |
| Tighten pauses (`pauses`) | `media-textedit silence` | AI-19 |
| Auto color (`auto-color`) | `media-color auto_color` | — |
| Match shot color (`match-color`) | `media-color match_color` | — |
| Copy look (`copy-look`) | `media-color look` | — |
| Voice cleanup (`voice-cleanup`) | `media-voice cleanup` | — |
| Mix assistant (`voice-mix`) | `media-voice mix` | — |
| Sync cameras (`sync-cameras`) | `media-sync sync` | NLE-11 |
| Beat markers (`beat-detect`) | `media-sync beats` | AI-27 |
| Stabilize video (`stabilize-video`) | `media-steady stabilize` | — |
| Check take (`take-check`) | `media-steady take_check` | — |
| Track subject (`track-subject`) | `media-reframe track` | — |
| Auto reframe (`reframe-video`) | `media-reframe reframe` | — |
| Find speakers (`find-speakers`) | `media-speakers diarize, edit-speakers, match-turns, export-speakers` | — |
| Make editing proxy (`make-proxy`) | `media-proxy proxy-make, proxy-check, proxy-discard, relink` | — |
| Pick thumbnail frames (`pick-thumbs`) | `media-thumbs pick` | — |
| Design thumbnails (`design-thumbs`) | `media-thumbs design, render` | — |
| Timeline interchange (`interchange`) | `media-interchange interchange` | — |
| Fit music & beat-align cuts (`retime-music`) | `media-music retime, lengths, align, clicks` | — |
| Media library (`library-*`) | `media-library library-scan, library-query, library-edit, library-check, library-duplicates` | — |
| Pre-flight frame & story check (`check-frame`, `check-story`) | `media-check frame-check, story-check` | — |
| Rough assemblies (`assemble-run`) | `media-assemble script-assembly, selects, multicam, highlights, social` | — |
| Review notes (`notes-review`, `notes-apply`) | `media-notes review-notes, apply-notes` | — |
| Color & light inspect (`master-inspect`) | `media-master inspect` | — |
| 10-bit master build (`master-build`) | `media-master master, verify` | — |
| Watermarked review copy (`master-review`) | `media-master review` | — |

## media-core

| File | SHA-256 |
|---|---|
| `.gitignore` | `306fd52e74fca6746e12acc750f232de15e71da917756a1270d74c91f5eb7368` |
| `Cargo.lock` | `1a6076a96f8bc0854100a65b5fedb9d10c3da15133d70a5e676d4a93bae243a7` |
| `Cargo.toml` | `171c458ef776ac1a741830b3364a70ab8f36f022bf8922fdbbf9e32c6f1e4547` |
| `src/ff.rs` | `0676e109abdf0d1ab8d4f4011748fa8afb361ef2397dd7a79b20aaf6e5ed52a3` |
| `src/lib.rs` | `f2840e8684dda80afe7f2dd2c281255b0ad5e788cc67d754f084d820bd26205c` |
| `src/originals.rs` | `72b05129fe2f6f6a49734bd6b4fb4a696e346a4af68de19b83f3934c0cd74a47` |
| `tests/run.rs` | `1626c52112f9c8fee1fc64bc6fa12822597758887a6ddf8974fe19452cd0e7b1` |

## media-tools

| File | SHA-256 |
|---|---|
| `.gitignore` | `306fd52e74fca6746e12acc750f232de15e71da917756a1270d74c91f5eb7368` |
| `Cargo.lock` | `da2be1e297000c953dda1efa3a2d714b60b2a41c08650c7f0290b4bdf7a3a6ed` |
| `Cargo.toml` | `334f6c2b6feed30ecb6ce7d3777ec0ef4c66d5db22938f67fa720c55d92a7753` |
| `src/files.rs` | `06d937d57f21eec60fb2c437b1c112ab7cc49543c2202159c872608a05b15072` |
| `src/ingest.rs` | `9cb8b52ff3f241921dc3009c2f4bc66d104befdfedf41b400ff2b521a9ecd7b2` |
| `src/lib.rs` | `11fe6288c3c5156faee7aae56e5ee4ac6428be8b082fe8c887fdf6f485779cca` |
| `src/loudness.rs` | `347f9804c289d16b3189e4fc9b3e73c9de11dee7fc3a6e5ba9ae7b7e39c8d3e0` |
| `src/main.rs` | `e6310d120bc42f13760f2600a378d00693fb3b7d7d5ce3f9e53573f6c18e60b2` |
| `src/qc.rs` | `e8521e08e1c50a118c6879f3e28e249fa08b0eda8957467ff426aace9e706808` |
| `src/shots.rs` | `a34ae84de35d7ead7f120d6cfd3cc51cda5a89d82cea46449dbc19b62bd7394a` |
| `tests/common/mod.rs` | `bc7a014f09611098ab66d3018ad2552844d95fc496fde82fdfe9528782ac2299` |
| `tests/ingest.rs` | `2b98732e137cb48919b6d028a38b37d3ad0da699492841c27ded2394756d2604` |
| `tests/loudness.rs` | `c00c4bd6256b380883a4a731f2b6eb6783b7b0b6571ff245f740e643300c49f7` |
| `tests/qc.rs` | `00e58cf545ee76716e230fe4655f41086d4006237408067d7158f71c16bc9dea` |
| `tests/shots.rs` | `7e5e87aa9180b4b11e5946832244ec7e8f28837aa8e2f3d8e1803cd8b869d18a` |

## media-deliver

| File | SHA-256 |
|---|---|
| `.gitignore` | `306fd52e74fca6746e12acc750f232de15e71da917756a1270d74c91f5eb7368` |
| `Cargo.lock` | `8c8f2fd34b2aa8eb8cd45bb6e9c18cd3aae81e501593a7599e776488c1d87de7` |
| `Cargo.toml` | `3b9dad2929439f413d9cbcfe9956a289a533bda8f6f02e34e0a17af6b8c73b1e` |
| `src/archive.rs` | `00eeacc69ef065791fd4673fbc0729746a861ff644bf88cf72b058116f1e6d35` |
| `src/audio.rs` | `3aa04c7f3362f2f3836135d701b871165c5f5f7bd8c9efcffae1d17d9eca4235` |
| `src/children.rs` | `ee49ecb221559cb2796380c310da82ef1c6bf65a0b8130abf903fbf38c3fe1f0` |
| `src/cleanup.rs` | `8d3bd17b867b7c69e12f727939719c2858b378cdd7c3002c45a57508b640a802` |
| `src/deliver.rs` | `100975a718dcc00f8214bf3532c90442c96de41ef2f347a4c9e367aefd9e57b3` |
| `src/disk.rs` | `c41af32ab0e535dc697ac28d157df42cd2b83c426cd76938d43ad823cfc641db` |
| `src/encoder.rs` | `9fbb0338c57ffe6271b4f498a4534e04c8852736b646beb484fc95f92bf64a4e` |
| `src/lib.rs` | `8fcedde17db930551c408fb91c72304c15efe232e684d95540898dd57a22ba4a` |
| `src/main.rs` | `1be5ebce0d5bcd3971d1b7b0a97c2ab76f670486def2f5f3989347948cd35c7a` |
| `src/names.rs` | `0d42f2c016badf877ed14c96d31e0ff171576358ebbba0db96b359746785b88a` |
| `src/presets.rs` | `247851b648aa8bfa59764c74b414e5885ac184fa01d74ae0db5ee453a4849525` |
| `src/probe.rs` | `e1e8cabce3b9e84517b13a70ea07ac1f7a965c0a96fff0a0d1dc5e6c9400d041` |
| `src/project.rs` | `06395eb0c1fedebc1862fd9350a37a7d5e3d5c5d68122a8cbbfecc2e19e42cd1` |
| `src/render.rs` | `9375621dc115ccc6a14e73ed6ec50184e82e2f0598991f775565a7b34e5a55ff` |
| `src/trim.rs` | `531f00ad5af35f541b93e488fad14a5914597007fd65e0d1723e0f99e103548c` |
| `tests/archive.rs` | `160606d8999db4bba5091f4ee325720c203f93e7a28bb6934d6ead1cedb21335` |
| `tests/cleanup.rs` | `ac39b776468ccb4e51ac5eee5368a1f1019be5323a72bcedeadea321cabc624a` |
| `tests/common/flaky_ffmpeg.rs` | `241aae7cc32cfd6ddc167a3e138f755c34c3071ca15314b4c86794c545c513f5` |
| `tests/common/mod.rs` | `aec814b038142424dde998f2b75c55f0319f07518068788a6e7c67d6a15cdb8a` |
| `tests/deliver.rs` | `ef1c5e35e722ce37b8e95e9513ff6461874167c93e45a03894d92086e209ccc9` |

## media-transcript

| File | SHA-256 |
|---|---|
| `.gitignore` | `306fd52e74fca6746e12acc750f232de15e71da917756a1270d74c91f5eb7368` |
| `Cargo.lock` | `7950119e23e461fb9ea78cfa330ffff323493ab9df5d47753cb2d4eade0c57e9` |
| `Cargo.toml` | `ab60a09ced0e8d07eae9eeec4ff1a52a2459af23318b48c863922b4874a14834` |
| `examples/beep_engine.rs` | `c351beb00e8508fa61bcfd3c4eb57c0a22d6a9189d46151f1e143988b351d060` |
| `src/audio.rs` | `1a676efb54ba40caedc771961db6ae9af57daa9f60497c9ba56e1880a5d674d8` |
| `src/children.rs` | `71e72f966b86cfacb6810edc0bd99c2302f77060e774f4beddea007b274eafac` |
| `src/clock.rs` | `b03fc6d16f97a9c12a89f435728b89dbdcf2ce565da533fa358a896664c44776` |
| `src/engine.rs` | `2df95da995e9de9ec1185b1982cc43e941eed5c9b4af94a6598a6148d0022c9f` |
| `src/helper.py` | `6a05e3a7a3fb7fa082e359ec5fe1fb86bd50d7ad0abe01d2f1084ea73faf2947` |
| `src/lib.rs` | `d4b901ca3813d6387c8d77fc618bd875de209026d0463bfa00e07f991f365506` |
| `src/main.rs` | `88201f3d65255e8b3e001d5680841c172d7ccf3c149033a7ab46aacffaffbd6b` |
| `src/numbers.rs` | `7dfe5bea4f146b41f7ac72114c672c684e9880cf537ee68e2868b54b2af207cd` |
| `src/search.rs` | `975b90e8374766dcdbbf2060ad156b57a974221b64da2f186e26c8694d557cf3` |
| `src/timing.rs` | `ce68fc8c18fc65886cc41199a92a290de429e69cf8c3a56cc72181e26ea119c6` |
| `src/transcribe.rs` | `4a0deb506a4b7c51113a8b3ef0bc88cdc0a9c7dd3471463e47b89ee7745e22ec` |
| `tests/common/mod.rs` | `3a24c04a3d4433faade2ce840608a447e2eac0f76680783285499860d1c9c0bc` |
| `tests/repair.rs` | `5b8c5b964d03904fe3abc814136d6c959e1228a8b125f7b09b25f1ffc5b89959` |
| `tests/resume.rs` | `cdbd4d19d0d0c3296274b8671b8e348c979cf4f45842708492ee6a1bafcec5f1` |
| `tests/review.rs` | `60587dfe60621c6e746670d3f4db5b29aea73f01934a822c68e20a4f34c1d6be` |
| `tests/script-main.txt` | `e4cedb24061797aa140a7c4968e2421951b79f6404193b9efef8befe8123c7a6` |
| `tests/script-other.txt` | `c06b7fd264e767e82ac32234c95638b0a96052970dc66c09750ea6fa7d2a6f2b` |
| `tests/search.rs` | `b45fb71ace1d997200a1c6e7eefe38d5cb0aacfbaf181091b6381af773c80b03` |
| `tests/speak.ps1` | `bff73acea5029757711dc6992d40df73c3f3cb4ab78d080a51b9743d78235cd3` |
| `tests/speech.rs` | `313f110aaa18fad7ab1bd9077545993710e9db4ebe75ee2b3a98fd91bbd3ae18` |
| `tests/timeline.rs` | `31b289066266a800be980052daca5a447b11b04124d0b9b32362e987b485e31d` |

## media-captions

| File | SHA-256 |
|---|---|
| `.gitignore` | `306fd52e74fca6746e12acc750f232de15e71da917756a1270d74c91f5eb7368` |
| `Cargo.lock` | `e0b513ee7152b794dbdee6268e48efb9a5a46d8235519628783256a3029f5690` |
| `Cargo.toml` | `9bae33ed8846fe7457baf24939af61d9cfc06218628e8579a0ce1fe9fe35b445` |
| `src/ass.rs` | `08f6e2d121fc46de7b62d30cbeb1471b52c366ac86216f0baf5fe8c706e99cb9` |
| `src/attach.rs` | `89094de128087699b89c82bcd7331d608ffb93340fe02154fa3c9880124d35d2` |
| `src/burn.rs` | `422b21abd0c1ff288cfa3b51fdad88c76c690c73030607fa3100f1136b944591` |
| `src/fit.rs` | `533833676a46670c63ec0cf95c547fae858ecbf186dc5d9edd96428d898513d7` |
| `src/lib.rs` | `41d6166d40f0768bb5a4b1c2677459e3a4cbb99410d0c080eece6ee63b25fffb` |
| `src/main.rs` | `5e63db20a08436f5f417ba1e6de002e1f3bf749ee89df11cd9e4f1dccfaeb4a4` |
| `src/markup.rs` | `25432b76b466a16c235534f0b234b824804787858edb49b8dc3de477df304351` |
| `src/model.rs` | `a4c38b6220adb68a3245885ea3112f5ab491af5b7e6e063d188c043bb7910231` |
| `src/read.rs` | `8d6d7fa4b14d44a772f115f418a89d5398f919193969039bbf7721a8530c32d6` |
| `src/video.rs` | `d759cc40390ae60b6b10660fe5cab7af06ac1c291c1ddd40d52f9566d515e099` |
| `src/write.rs` | `fbec80fdf93204c837bd190e78d6dfdf4b86733c6029e486a61af51995b932d6` |
| `tests/burn.rs` | `2371a352993885a79aa0d3b33eee0209d665a052e7c56ae4a7a68f9ba248c132` |
| `tests/fit.rs` | `67773b714f49770e9cde1fc9dbb10e3700fa51131bd1ae8de9e8253a822810e9` |
| `tests/fixes.rs` | `ff538b5d9422f0610b06fb560d157ea3dcc33a8e243686a054d50b381bc5b739` |
| `tests/formats.rs` | `ee9f583e3c8b05e7c118c972ec816e7985199d5c8ae35021daff5a5d71f2dcab` |
| `tests/review.rs` | `59d5defbb4522712bd0b5edfc8bf1599c3fc795abba679448461e9914266dee9` |
| `tests/speed.rs` | `cbb9bd7f12af6a623f53748e52b3a849512ab37a90543041ccf02624dfb2cdc1` |

## media-textedit

| File | SHA-256 |
|---|---|
| `.gitignore` | `306fd52e74fca6746e12acc750f232de15e71da917756a1270d74c91f5eb7368` |
| `Cargo.lock` | `692b19af02d2e6ea44a18e8cd3997e97e00713f7495abde7463f1865d4121b52` |
| `Cargo.toml` | `bcafc391ad614842f23ff20dccb06ff249b9d378de8ecd6afc3887c7c5f57bff` |
| `src/background.rs` | `ab5fdd2185652747a8ba23cc269d3a32d2f89919cc13a8b0a1d304b8e2b01d6e` |
| `src/edit.rs` | `423b4a6ba1091388692badf5fc7e52af8c5422dc790095d6c15fc26fdb05cecf` |
| `src/fillers.rs` | `b763ab591b3147452a06adf767adbde66858f4c4c2e624325b70893158dc994e` |
| `src/levels.rs` | `ae24bf84204d50d821d12f7bdbddda23b516a713782510a2c1e2246fd82d5c22` |
| `src/lib.rs` | `627b08024a7007bb66c76c8379cdb75ccf6e6356c074fd2c0a9333370c31417b` |
| `src/main.rs` | `b58912ac7d39879068a78bd80968c960274826d0d0179fbc5e984f3cc6204a5f` |
| `src/media.rs` | `30ef562b782d25d7e9107ec0654ed143d49a8091f8744a7184476dfc8d0f46d7` |
| `src/preview.rs` | `d0ae67f4a17e1d5523daaf8629b646950fb506202ed537df21b0828e7211a4f2` |
| `src/silence.rs` | `7b45d81f69ac2e64d0ae6961f3a5af155952ba5b3e22af8b8939af4d85885064` |
| `src/timeline.rs` | `00a36785dc7721729abdd4656a9e7cb9ba82d8180fd2316d20a9667634d252d2` |
| `src/tone.rs` | `9353f2739ad0e2112c1793c90616e517c722cc9ec9cf9b9c65bff6d949b0c3d3` |
| `tests/common/mod.rs` | `83dd074911932f007ac5b08304f631977a3d151335217476bde922f502493699` |
| `tests/edit.rs` | `45049faa40bd7bd45cdcd4b0099157486c6324a612575e49ceb4949a205cdd96` |
| `tests/fillers.rs` | `544f3b29187ad95135f2e1b783ad0188b7d9fac1fac6c6cffe6a068b39bce27a` |
| `tests/preview.rs` | `cd240d2a7ef66729a3cda4cc30e2f819c2329385554311a4764d32db334bae3b` |
| `tests/silence.rs` | `1f075ae945276b739972fb98c099983ff528a0bb1c38539aef4ee173f7898241` |
| `tests/speed.py` | `bdc393dfbf89ce7e7fb2d57a4aea1944cc5149f40b07a52895e0b75cd300a8c7` |

## media-color

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `689840bb2c68bcb8b5d861eaeaea4b2d7cb1381cdb14464426f7ece2c87c83e2` |
| `Cargo.toml` | `cd8997c808d30d2b5d4860c069949f0e533cc521499843828c8e096f980e0386` |
| `src/auto.rs` | `44719c32a6e641ce04b98a5139e4dca47e16b08ddea8951fb1e85a0a1cf340cc` |
| `src/change.rs` | `77c5fe27c4406ee84d1c26426dfc30345d649ad69c2c8bcb2f9dd3315009a062` |
| `src/chart.rs` | `d1f32fd59e6ba5b4990367394badf8fd944d976e0ce75dbe3329bfe34b56a639` |
| `src/color.rs` | `22e4dcfa288462e07b2fa07d120829d52b9fb3039ec1232c062ec1aa8979e0ea` |
| `src/grade.rs` | `05f820281ced8662ffecb2acde9cc346c3ca1c1808d8b4c804f3145fa49d2336` |
| `src/lib.rs` | `06f92c3166d0fa0008d709007c27c7d1a81c7cba25db9eb9bf72731e110d5949` |
| `src/light.rs` | `e67f7ee18b1bcaff05337983e9ab8f7d4a957843593d8c1db4f249ecbc10fc9e` |
| `src/look.rs` | `3af3b9a087874ad5e5799e3c116024b3c41275b7c04f5a48497b2b5e0cde471a` |
| `src/main.rs` | `be7de52807f10c11308ced998dcf7c4255b2fe30118c8826f62bb5aaf9d10864` |
| `src/matching.rs` | `fa80bf36b3364b98cbd392f5498559dc8b877dc35eeec29a15ad825794f26d25` |
| `src/sample.rs` | `adf436234ba0044e7191f01e63fe1447bf84af00bf839eb4b7b5fd77f7e45e1` |
| `src/shot.rs` | `e20bab98e20ac73bd61570eb28b75fa997bd03e2ae44cd314f08cdb4389cdf9f` |
| `src/solve.rs` | `0e44e44ac4a6308d6db895e4e499986902534d7d8aa136f6320b3985e92d7203` |
| `tests/auto.rs` | `e5c173e5a49c5294c4827e0f942f8b5bb0be5d3a30408e253973de51b4a162a8` |
| `tests/common/mod.rs` | `0d86106c5bc8a4f8bfb8ec079216b3c21c7316425b34ca0d4589bc72f01db52c` |
| `tests/look.rs` | `a1985b58daf5d00e4865182d1f979adf17e3b5cc38342b0de2899b113935c40f` |
| `tests/matching.rs` | `4327230f2939229f04338cb0732232b52fc8206489c2a3ffa44873d51e689b26` |
| `tests/shots.rs` | `a5e8ea2f5ae70997306c4de589f2828df881072e3346b48fc2e08056e139d3b1` |

## media-voice

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `f2bc5fe818fe4f6d4bc11cada952116f22f0a9e3a1fa9e94b52af7272d31f79d` |
| `Cargo.toml` | `477dd77194b8a68a0b4c232b725577de226734076038102d66610251664150c6` |
| `src/audio.rs` | `9a9eaa2a7a5a200af9a36c02ac810b91996d5201e2faf31df9d2cfa7840840f6` |
| `src/cleanup.rs` | `3f34df3e2e692540a31bba6d2c3e0c32d11b07bb5857feb402fdde68904f56ce` |
| `src/compare.rs` | `8a4447f71a3e842c9b3e7a8aeaabc1665ce0c1f382036d5133c5ba920013355b` |
| `src/denoise.rs` | `80cb82c16ad0be54a5f3c1e3f73944cfc3da844347f50267e932df74ec3a38c6` |
| `src/echo.rs` | `6657ec746bc41d07936e4ddedea0011d779d48aa4c40604087200bf7ab921165` |
| `src/filter.rs` | `14805d3a5daf79665cfa1c956707dceaac17b2598d1893687868d5bd2da86e55` |
| `src/hum.rs` | `7977d4ee152924d930eb83c8b88acf599405ae3b0291a80b530cb97fd7b892f7` |
| `src/lib.rs` | `907d32d66965db1cfed812aaac675796b380a390fcb6dee7ab5eec12e789513c` |
| `src/main.rs` | `4126878c57f020bb90ef4262665fbc0e8097155631596b263771ff6f37fffbcc` |
| `src/master.rs` | `846d8e057610958897a2d0e4290587be022baf5486115627d9b7deebb123a8d2` |
| `src/meter.rs` | `d4196380a88f217dae2123fd2bd299adfbddbcc0296924309a6e2aaec3bca012` |
| `src/mix.rs` | `a441e13eb0173e13eb9def59064c730152dbabfb5da72abda1bc04175c9cbbb1` |
| `src/plan.rs` | `8b4c84805a87aeb31cc61921bd696340f589e0cb4648ec72c7af05de9223f74f` |
| `src/render.rs` | `ff4963670adbe569f57cb44915d0ad83d9592b4852f608729c2c792a30f33827` |
| `src/room.rs` | `a3495d03fa6c8ed194d2cece1dc2b438f6265549fb0dc51934783ac2dcc6ec2d` |
| `src/stft.rs` | `f803c9b536919de31d0996bcdd2fe6b8cdbc2ec12178a80e3574a2f696d16a66` |
| `src/taken.rs` | `675c2dfd1dbd95fe51bf232cb9fe681c6d32d607cd074b30b8ed1a733e729a17` |
| `tests/cleanup.rs` | `6082725d45c7baf30eb68df9aa6b5a99a24ba6d5cb3f00eb5a5890c84e2ee2ed` |
| `tests/common/mod.rs` | `4fa01a5d108065d46397c22e582beb67e373064474eace3ac2ba2601e3d487bd` |
| `tests/common/script.txt` | `35ddd1020c0ca91e967dce74ca345b6d2cd11ed69cbf4c716c8d710e0e813017` |
| `tests/common/speak.ps1` | `3dfab18237a286bc215e64f4f01d55756e01d6ce719b0c638afacc6bcd966d26` |
| `tests/common/unseen.txt` | `c54ea629411b32fe2e5c2cce92de9876d9688634f795af7d641437337a1ff84e` |
| `tests/mix.rs` | `749a26ccdcc79a1b05e49ca26e8d63582cf83d056667887efd3f0610e4aafa3a` |
| `tests/speed.rs` | `47e46f9db9fd46b1df7b52fe4e966d442035b14a8ee139be0fdb4436ba02c503` |

## media-sync

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `11627ee762e1eed4de380daac7ca9bc56a2ca7d7bd8a9a8bfac166ba2a3e5bed` |
| `Cargo.toml` | `b506be4e0ccdd1a634cce5c9e7d8b1dda3804512da0773832fb7b93ce848cbe3` |
| `src/audio.rs` | `beafabcc0ae54f7c4937d4e4687fb1c9eac583e8da44150b635dac02c2dbd009` |
| `src/beats.rs` | `6976ef0752709d4b2e714de16f83457cbbc12bc8cad97b26f6f1d56b7831bcc0` |
| `src/lib.rs` | `81616b00d92806f93cbc93be783e7396e549832d2520af554727330de66b8a91` |
| `src/main.rs` | `1db8e911c91458c613cdb1c02ea35515ed756bf9c5de35bbd63ee56fecb5e98f` |
| `src/render.rs` | `f5a293504e311ee1e75af6fed5c235a6dba397569c4f4bc19348983834ea115f` |
| `src/sync.rs` | `1705dc540b6f90c58fe103c2bd4a7e8f4cd56406b492078faaa785d3e4a71e25` |
| `src/timecode.rs` | `3d5a649775bc96ea2b018df76dc2ce72856e2f389390f71f89033eada49357e6` |
| `tests/beats.rs` | `e9735938bc6a8273774e47f2cd905eea444ddb285db61958e11ec9f69fe822c3` |
| `tests/common/mod.rs` | `328725b5dc0002f076526af9736be341b3615f75b5d9d74d7eddd1c0eed0a668` |
| `tests/review.rs` | `544264ab752786ae7e61e1db0e5d6954b3fad00ed2e4fe176d8e4b156efa6ac8` |
| `tests/sync.rs` | `86173df30d13c990cd5591733d9bfb1c5420d2f21a04cfdf9fdfe018658116e7` |

## media-steady

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `955a9a1f38e73cc9a98d77e5927f2cd8f61efbda7a6d8180788e4ea9e5b1eb49` |
| `Cargo.toml` | `85c8f80a414114998cbd37a6c5de398708c9afdf737848a01c322b427d03e062` |
| `src/check.rs` | `c5a67e6ae38904934912b041ce92ba54048640b23323baba4e6e8f454e8a5817` |
| `src/focus.rs` | `15330b75bb58ebea74798cdd4be9842cd0ba2ac92e82bfe7269575c6f3b58837` |
| `src/help.txt` | `2b3f801a7b350308559b396f13dbf0a2d546978c3fa153504f9cffba1dd6f489` |
| `src/lib.rs` | `1e292177564040815d94b1749ef6fd1a171d3cf01fbcec61a93046b0d3b6a4bb` |
| `src/main.rs` | `223c0127524aaf4e266ab2e145a5041bda6d79f15e773c7238c1d0e219cbcdb0` |
| `src/own.rs` | `597818e754c4ab06dd5398feeb6deb2e6e40ba9ccf5f5c03efb64e2ce2d864ca` |
| `src/path.rs` | `42227b03ebd5a32724c3da8b3c027437138b69fe3651bea7dbcbe1a4485b660d` |
| `src/pose.rs` | `04581222a34a7fb64e7aba65c0a5fcf63b5a4e04d813676f29f13c0db1970872` |
| `src/sound.rs` | `dd1eba4171e56aedfaa00d6229cf04d075f32b08b8a5006101a03ee09b692c88` |
| `src/stabilize.rs` | `a528cb0a21642f5e5afc1858489c4c64e0dea8f27c9306dbce4494bc270d235f` |
| `src/track.rs` | `b792acb5c0f4b782e4edd426259bc18410c83d252d048bb6a61884cdeaa8ac15` |
| `src/video.rs` | `0a2412b146aa71d325751e4c3be8d7c072cbb8170fc099b9786c32889b2ef350` |
| `src/warp.rs` | `4549c355f5f5a3fe81d134c91604895c9067ffb0c1ad3978d4cab6ab96041a99` |
| `tests/check.rs` | `92b55c4132197c00bb5ebdbc7f55b48cd1736b5662b36339d0aedaf478a7f153` |
| `tests/common/mod.rs` | `0453678ee1422a51f8ab55a049a7a1be6a36b9ec6c9299badf7dfc842a7bed9f` |
| `tests/formats.rs` | `76dafe07d47e0fb75e7ea2457346975490d0b96ab9622b83575b442d84f9542f` |
| `tests/stabilize.rs` | `ed5a62f7b4bb24c271c2bd037d98f206d751dccf35682a6a132710ba435d1cb8` |
| `tests/unfinished.rs` | `f54586cdc30230daa0a0b69f84f800d30056005fb4d988d084cae989e21377ea` |

## media-reframe

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `e0ef6bd321a04ce9037efc8757e264b10a10345961218ded4e70077d957caed9` |
| `Cargo.toml` | `f616fb46ddfd44e1a6fbd577e42e43f3e9649bdf30e3e7aeab5c5896e5f43b20` |
| `src/camera.rs` | `de3ea29d74d9ca1f981c74664c46dca49deecd1d9bf113bed6b7742e7e51cae4` |
| `src/follow.rs` | `df4bb89621821647ce4e21d79ad0372aa0134bed103929bd06555b6b6a588e63` |
| `src/help.txt` | `8ad58aae4097f3564fcd0eb2f432d5a332659c0708ee41d51edc354acccc8aa3` |
| `src/interest.rs` | `de2a42cddd6be471db3065113095132f7ddf4e20b551ae2cb4973cc9f0152764` |
| `src/lib.rs` | `48e04526f2044b75597e56897b8927f6b4a04086f6f932d1de033109770f41f1` |
| `src/main.rs` | `5b85c7074053bd58735f5f7885ee6e3fcbad8f028605a5abefb34cf16976d89c` |
| `src/matcher.rs` | `ac71652389633f3b8048610a8da44aa2aaf8cd2fd94084b6984a5d5e010754bf` |
| `src/os.rs` | `58c7bb6fe94dc2aea3fa198d61fe0be59188dd0c14c76691f41e1905a363af32` |
| `src/own.rs` | `597818e754c4ab06dd5398feeb6deb2e6e40ba9ccf5f5c03efb64e2ce2d864ca` |
| `src/reframe.rs` | `98d8769940ee6096d027ccd0729d799314185daf387cd2f94184f7fe0d4fa04f` |
| `src/render.rs` | `3715353d5274d2cf1679394ca6e36f140b2df948d3d26a79056453c71ea6e344` |
| `src/track.rs` | `9b9ff61068e51fa8e31a55a32dd0c9e9e46e8e93bcea0faeb0b62bee87c7b6b0` |
| `src/ts.rs` | `344efe753542565ae98db59c18838cfef9f7155f427714aca9242d6a148333cc` |
| `src/video.rs` | `69e5c4d4f5cd6a62f38137a490a22770655b18fd4faef3e99f57226f663aac39` |
| `tests/common/mod.rs` | `a18737d78dd7bd0f144189d1fc132010674b66927ee0270aaa9037846cb0e3de` |
| `tests/reframe.rs` | `0e36f002a7ad799731a001c7b43570ab715d13fd9354feb44928b95e9744fc36` |
| `tests/speed.rs` | `750e194de917ac9fd64091b807114bf174f4ba41c32e316cf3544acf3bb972c8` |
| `tests/track.rs` | `365771068e4a0c99965ed8037de2159fa43259d18d3d5cc6f4c314ded5922d44` |
| `tests/unfinished.rs` | `cfc8225be48a5fe95500eb1d9d0a1546be125b325b47bc8ec8feb914ba614f58` |

## media-speakers

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `1de458335836006cf5887a9206d81c1a9fa43f9b6b7221951a334536d00dbe0b` |
| `Cargo.toml` | `c25d83d1caf504cd46d716f2734c3646a9d8d1aab645af40f3dff1e03c6e212c` |
| `src/again.rs` | `3fdf4bff80aec0abff844c382b699af8fdd9b633f8fc3b117b088779b9ae2a9f` |
| `src/copy.rs` | `b6fb2234fa6ffd874cea27212401c663b95fe8396979d47240ecd2f805cf1931` |
| `src/diarize.rs` | `7bd82d80d4d00ba933ee0a3e0bc6e0e5f3539cf163f650a21e7e687266e8823e` |
| `src/document.rs` | `2881b432a4ecde21c53e3f29ccdb7ca416badf0f908929bea3373db5e89fe5f1` |
| `src/edit.rs` | `66ce978696a4748916b8313a1e72b8de2703198567bb6081608df70fa949718f` |
| `src/engine.rs` | `94111b182c9d6040ea05342316c237ca3b1efb96bfcff80cba012cef4822fe65` |
| `src/export.rs` | `422210a4f8029368999661fe4529c22215e2dd8497961e02cce3dc9ae8614dc3` |
| `src/lib.rs` | `e395d5c0aefe4273d19f7a5824651f2a73e6f771b0a0446f29a470548978c07d` |
| `src/main.rs` | `986430c856437933a98c394bc545ae0370870f43b6efc2651837084553f79547` |
| `src/math.rs` | `416f8ceb9f660b5a809957fc13d20f3ad7d3b66aa06b3850e556a43c467e0c2b` |
| `src/os.rs` | `2a47b1ac75b0ed455b8eba5567c3a96155e717a728b10d72d64eec7e21264401` |
| `src/own.rs` | `e962f62ea175b7e8d84d3293727a81ecc71c2dc29d81dbdcd92343b81e8d5c40` |
| `src/reliability.rs` | `c531967e3222b779569ca9b0fd2efdc645e1625199a47ec5c7816ed2a96dc09d` |
| `src/sound.rs` | `280037ac3cd000f3893759c87bde288a8ddc4bd6ee601f9fd1f407b37c2becc7` |
| `src/voices.rs` | `65b504d0d5d91d307cd915905bce218505634763f34ae844e19705e1f4e3e4cc` |
| `tests/accuracy.rs` | `ddeb6053fee8e3ae79abf8f1e5342b6d003918bb914ee7525947bf1cd1018a0b` |
| `tests/again.rs` | `04101759b405be2591b46ef1105643dfb5593d5350acd3fb68479ea90cf23c20` |
| `tests/common/lines-held.txt` | `c4efe10b72aaf6e58f8c79036c9a950c29e597842369d74844f7ffe824cffb73` |
| `tests/common/lines-long.txt` | `4a1974ee33ca5557e862bd2fd2f02e4c382e0896c59fce55b3affe20665eb278` |
| `tests/common/lines-tune.txt` | `a8c2ee9ff9471c32ff2b832f2de5aef8ed04d5d194a4acadfbd39c2f301d3874` |
| `tests/common/mod.rs` | `718e9161278fb167f42e15f72f3a3ce39ba47bdb5856b095e58140d28a718eb3` |
| `tests/common/score.rs` | `557439119af9a8ec10e5ccdc449cb3b45db808bdd5f449e53e9e5f6553076e5f` |
| `tests/common/speak.ps1` | `2d359fbd0d7029b7e62cfbf87cd35da0699e19e11f8c35a39b5d4f5acbac50c2` |
| `tests/copies.rs` | `b4c81006ed53eae51603da62dc94bd2d6512664f158f040cf720f2c0567d0e61` |
| `tests/edits.rs` | `63459c38fdf0946455a1b66b5b22650f33f2011943bc6b842a08052360e4d90d` |
| `tests/files.rs` | `b4aeb60f1b236b419b54a9ee4df2885287e9ab3d899577ad49fc88f7e802daad` |
| `tests/jobs.rs` | `68d83cf88e36b11338038ef10ad731fc2a226ea3670f1a3fa9ca4a0d9b155554` |
| `tests/names.rs` | `6c71b84e389bffbfaf4d2292e06b73b64c5fa625ff79794975aa0b5e4563f0d3` |

## media-proxy

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `84dd95da19ea9b6fd2ff92e4c045d67b082f139a8ff12e9954afaa64bb13cf3b` |
| `Cargo.toml` | `8b40ef5f05076727305620d20c62eb80fabc874411616f7ec017ea8f678a4c3a` |
| `src/file.rs` | `28dfcfacc4270818f6213b029b8e1b0f34e00136ec98d6f6c1fcf50db5c517ce` |
| `src/lib.rs` | `5ca00ff8ebdd79304a1f6ac59cc4c2891a08b861fa1ae2cf9d8e01cbd15339ed` |
| `src/main.rs` | `9f9688e91445190c384e31b7e11ac6387e5b155d6b952b8987bc8798ff4c0c45` |
| `src/os.rs` | `f44c28d95386c946e9107c28876cd537e6ad0a00919cbdee98402577211c9287` |
| `src/proxy.rs` | `d960bcb4de36bce2b91a5be381cd526b28ee446d842627b9ab35c3be7be2d2a4` |
| `src/receipt.rs` | `b7645a7f8a1932220a313e7d560f7a9a50f8054b9e2ce61401445257153faf18` |
| `src/relink.rs` | `1581bd469e70274ccab7de6c071ebca12fe34d5162c5ad6e579f47cb1f49ef32` |
| `tests/common/mod.rs` | `d54e589134cc9fd5c1cd4c355475ae5c9ee8a558de4f8759ec78b1ca85b78139` |
| `tests/limits.rs` | `3e93d2a3a455ac7a72f7e330bac444dcbf7606c2154d7fa66ebf0884c5aab5ff` |
| `tests/proxy.rs` | `5ab4dbacc7aad24397404af4b18877da5f757f1f08f6c49deae3399a18afb6d7` |
| `tests/relink.rs` | `e3cd012f2a5eef841220c676c01d0e436dde9b1ec11e569de68e98bcac53b433` |
| `tests/review.rs` | `c9140d2051d14a94aa7faf66d890640813ba2a82e0d3dd74c4178a5f44458123` |

## media-thumbs

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `d1ceebcdc6c743146a41831c1e4c249ab8188138004aa4948b1fc424fc45aacd` |
| `Cargo.toml` | `d9636c3352aa6e523925900d72dd6d6698a21e7dd93dc35c64e6cbd7a1bcfd88` |
| `src/check.rs` | `3cf490018b054c139c4ba6046a10ce4aec5a7479ddb77970687cba0a3484a19b` |
| `src/color.rs` | `df1c99ba736f80dfd0285828883f21c6362ea05d6073a689cf6ad9987bfaace7` |
| `src/cutout.rs` | `c1c94b961754559a902789091d93e1fa0b4f11dbef6f80bbf446be6e0f11c803` |
| `src/design.rs` | `e14f8e52224738092b3911fc3dd68e8b7902f926833c122a1efffed74db45678` |
| `src/files.rs` | `666fbbd835cc4049d19f93524997f22619f9e17f38229a06061b3c426d54f111` |
| `src/footage.rs` | `14e9cc86f292f28a6eed8368907a5aab802821fa43cb5aa7f6477051f0ff76ef` |
| `src/formats.rs` | `353d13959fcff6b8125780c6b1a46c281284b33e61a3eef5d165225b6a1d81b2` |
| `src/layers.rs` | `dec76b02c8e7c282c8a1910010bda15085a7c1e5dda3c3e9b0046018856674fa` |
| `src/layout.rs` | `ae1684c3dfa4ec841dbd56853126428c1aff6e7be1d1547ba421ebaff6037fe5` |
| `src/lib.rs` | `26667126ae678f84bb442be1c71f0fd7a40384c95be59bfb15c20fef96d2b2fc` |
| `src/main.rs` | `90f45ebc62e1fa96648f47251e09afe44810e632aced0552e66c936a28d5f436` |
| `src/measure.rs` | `492f41b61e1111e26a5bcdebd15f62bfb551c6f1269ac0a36c09850e1a142071` |
| `src/people.rs` | `e80601c6d9d2b6310fde2037fdd7526ef4c549558c21d2585f5f1dab43217f55` |
| `src/pick.rs` | `a11fc286c4d36dfbc67376707499655e6957870813ce200ee412cd8a85165b02` |
| `src/picture.rs` | `6acbd69ddc2780a7cf51fa3a50d7c35fcd05d7072f6c113dcd75389268a9db20` |
| `src/sheet.rs` | `eb6cde138862d87b7c3ca389f261646f7173341fdc45461fda7e17796573f9c6` |
| `src/sight.rs` | `926e659322ab48c115dc8e4782fd2231f66a162723bd7f10ae5ce38746048e88` |
| `src/text.rs` | `56ebf05a36bfe39b05db6872b34c67cb78aca26fb9c71b72563808d7170b7329` |
| `tests/common/mod.rs` | `cde939d5b52bfba00c28eadce3be66924255c6e4be7c21fefe79fd8f34b8bf90` |
| `tests/common/paint.rs` | `06a076796eba22d9818201769c38996a7efeb2e8aca810c00ebd6a3b3babe198` |
| `tests/design.rs` | `f32594594e28a5f511370eccdd8beed3763520fcd7d92945dda377aedc53a21c` |
| `tests/footage.rs` | `1ef796e5a33dbb7d2c203256ab51644b9d74868e19809b2a24aba3b1900c934b` |
| `tests/pick.rs` | `8d5a9179c28e3d5cfd75ec233bd3ac4acd91fe8f66e58815ec814926aa29ad0e` |

## media-interchange

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `ed8bcb9db0a346a39298c4fbb81bcd1877f1331435c91830ff7cf373e260cd1c` |
| `Cargo.toml` | `80d77635723f3d6d7300ec4a7736ce87003cb1c59dcb20269ea7c73a195c7659` |
| `src/edl.rs` | `4706adbcc2df0a66533570b4cb58eff2194af027f4ede930217c7621e8b89a27` |
| `src/fcp7.rs` | `ddbfac6f747e02c396af053702c7b682a8e39ff067b2e4262cc2e8b451f14f08` |
| `src/fcpxml.rs` | `f52d0b5ccaa52145e9b5f40fe5c6d295e39dc28421c3e66efea7f1c4d0332ac0` |
| `src/lib.rs` | `1ceab9b0faf3b493f8e0255df809f5e69bcd71a876b051ba9f0932f95ca87f71` |
| `src/main.rs` | `42cea2648e47a64f5d8a57a054f926d4903d6c8a404c065b7ed8c61c29aebadb` |
| `src/model.rs` | `850386f5bb8b3bdea5b924465b9f6db872dd1f92d998d3b8f004842cc0f8048d` |
| `src/otio.rs` | `3654f148a6873f5f763f3db4c22a2df98dcc6648dd97223e52ef3a6b277ea940` |
| `src/paths.rs` | `f3ba27db7f4d7510983656cea9e5848ef2a0bd49b8c0c0410007495a8327aa74` |
| `src/time.rs` | `fd9337ea19c99dbf3e36164a8f24588cdfe929ed1930cca7a8e801204c43dfa8` |
| `src/xml.rs` | `eb4ce3adafb54b8b38c2e23a915ee8ad0d7bebfd65d9095cf464039365df8b1a` |
| `tests/check_outputs.py` | `c1f0de76eab2dd2ffce91c3a0d150d1ad4a24e90333ade13af26063ff2327a21` |
| `tests/details.rs` | `2802ab7cb3c7138de167f4512452abdcf10954579a615846a01f745b16bc3f3d` |
| `tests/fixtures/cut.edl` | `d94f2142e448fa8254a7aa2fa4bde05eb89eedb94b87740cf60e27a2b1881524` |
| `tests/fixtures/cut.fcpxml` | `a4707780861a036bc2316274b76f9b05d590f1ed8c2b9967bd43c263ed65adfd` |
| `tests/fixtures/cut.otio` | `6019e92581db695965a48c2a8a0645008e11132320438cc5f88308a7fd81adbe` |
| `tests/fixtures/cut.xml` | `c09a5efd810cda37ac50ba21f4c0c7b00517894dd38aa2140938f1ec5c9558ef` |
| `tests/fixtures/extras.fcpxml` | `d484a2f191be07544ada474d65c719e4d6db1191a3f18c32c3087ba78bfe0e2d` |
| `tests/fixtures/extras.xml` | `411aa1d07b059b867d54834e1184f292a2ef4c4f16675e2e7272e5e48208c37f` |
| `tests/interchange.rs` | `d1420e3c3c436d08cc8772fdf2087c1057159dd766a6c8c17b1a9535ac384d3a` |

## media-music

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `552a2527bf45468235eb45763b3452fd4d1d3b18cde3bef561a9be0099b9fa29` |
| `Cargo.toml` | `f10632cb0d5f680e7a50b9e5931d8f97826741af55622737cf4d1bd8b79129fd` |
| `src/align.rs` | `ad03c2bc9d8ccafdc6b9da35b9dadeeb8890ff60e8be16a9d7ca93444ef2008f` |
| `src/audio.rs` | `0fc6c82bdd54a0b1bc9f99cdb89dd9467925e42e705005a09877cdd9ca59276a` |
| `src/grid.rs` | `03407a0da6783e692dcc32836f7dff74e2a130b36caef8f2ceaa9f598ead144f` |
| `src/lib.rs` | `51c2894c62b1d1d56f74d8910e278f3b2a84627058592c5b3b54a42ba64fbc60` |
| `src/listen.rs` | `1e9ae523c04eac14e8b89982f0e5b25106e5d1e2c242f4ca42ac622d5a5e0b49` |
| `src/main.rs` | `0b8ae31cf6a317237e75786121c067e375ad8b289e89a61ec8c2c95efca90431` |
| `src/plan.rs` | `df3a2305feb9966f693159cb36ebe0f6ef646ea2d87a42e8a72e88b14a231fbf` |
| `src/render.rs` | `5322523135d75125b7cd002129815d7a5845b086a28d16201672165e11e5749d` |
| `src/retime.rs` | `3dfe7c40f0081b422888398ab43c031493401267f9ae2af8441f5b7ff2e71d81` |
| `tests/align.rs` | `5a0cca20591247f9f224a376ca48c3604e284d0a6e5471b23b3ff3ec99e01719` |
| `tests/common/mod.rs` | `0231edd5ebe3bea4c2aa6f2c1a225f9ae736399648be63e98d9b5c6b5684cdfb` |
| `tests/retime.rs` | `337bee16bc35b1e4c278b8e4cf744e081382af53a23c05f1e35dcc93f3d553d7` |

## media-library

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `ab1b8b3595822c6432637fb9f3ad1eb7271cee4d6ae0040cfcc7a15f37c3db55` |
| `Cargo.toml` | `9136c5ea456ff6239c2ed4b35d492bf7ad2fb0f90aef55c62610a46260c9d84a` |
| `src/dupes.rs` | `c48f0dfcd5862131191e9946a51ff7c9cca7dda964d36d3c8c44466544e61378` |
| `src/edit.rs` | `b528f450b0332cf771d6773d5e3f1a2322a6da8a4998d216d52f92a9ca687413` |
| `src/files.rs` | `7d92aae6cba843e79842ed7195ee77c3fc4b12b02e8dd6bf12b35f3eae8b8f86` |
| `src/header.rs` | `2a689a25bd3d1ff0d3b114d77a662817f2071f59cad7b5833981843984f5286f` |
| `src/lib.rs` | `28d4d5703dcf824297ec0bd02379b100730555836799ebe724da329bc0efa3db` |
| `src/look.rs` | `284aa9162771a38df4e2ff0ee070dac28e21f1bb56a4746662753e4284c34862` |
| `src/main.rs` | `90f3de21c5b8ddddc4db0b1f812594015b205fcd6f94083821b151265cbebe38` |
| `src/print.rs` | `7bd3a4181c071ee3855d14793a2e87b7754445cfc0112eaaf39a9a66b508d113` |
| `src/query.rs` | `1c574a1488fc7bff90fb57d31b78a15b085865e972ff89f3ae22d2c98b41b2da` |
| `src/scan.rs` | `4a66d3562e3af1654bd9e98a6312c2e1b6f829963cf8fde77e418924a67b1119` |
| `src/store.rs` | `c98a946b005fb22b97f853faa417b92516e177455a74ea9edcc846d91ff5c4ba` |
| `tests/common/mod.rs` | `dcd85d6cd39ef027620d1700ac9ff4daa576d2521db0b977cade2815fc15e3bd` |
| `tests/duplicates.rs` | `69b605a32865199cb47fb05db83f588fbd1b06f49a09781f5feb71153f0e7bab` |
| `tests/evidence.rs` | `48344c566f09381b6b8c71d449591ef1015cb9d5e6797f5571815090397bc92c` |
| `tests/header.rs` | `07178bbc3673544be8b1a8d380b962ecc0f9d3de856ba4648cba1b121340e93d` |
| `tests/library.rs` | `a705aec15130762598f982c78ad01754ba08dd4c035d36ebdb08044f7a69c3c8` |
| `tests/review.rs` | `85432bfbf8fc8703dc710cb8dc2f248e68e751e46600e7569e5e540ca103d7d8` |
| `tests/safety.rs` | `aaea7013bcc3d1456cf4deb7ea21f541df5b7640fe230ce63672e6fd6838127f` |
| `tests/tune.rs` | `4001abb7119d3f2d23d8646864692a06add9dbd678e64f9b6e8e355d78d8e422` |

## media-check

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `e83ba414b496333905d00d9b49c6c236f4f2bb9ed99324328e78b4a48ec16211` |
| `Cargo.toml` | `7e1d3042a8c209c02e6bd507b079c9db9d335c8be1a4b557c72c905e9e875559` |
| `src/continuity.rs` | `4f97716e3a6a9afc111443eca70706bac8635620197029c02aa8de775b333520` |
| `src/edit.rs` | `7315bac75450ed1150ed70208e35dd18b961cf6b4f8b72bae86ebf5c3a2543fa` |
| `src/evidence.rs` | `5470e464d75cf3e324fe9f4cf839851f863f6124326f290140579997fcf5d7d2` |
| `src/frame.rs` | `2cddadf32d95614e3b84485f02bad61e2e475fd088ac03dfb090022e66f6b36e` |
| `src/layer.rs` | `f6c07ad93f4394557dc6b959fb222c1e5bc373d0aaa95915517732e98328ef9d` |
| `src/lib.rs` | `feb86eaefba9de3a74be1a8958c2f60670d5f4db8794cc7a82f588931fa01b0f` |
| `src/lines.rs` | `29dbf468df26ca577aa7b985730f3efffb1e61007e0181bf41d150836130a8eb` |
| `src/main.rs` | `6c314d3a6306b1c076960b3282afc9c7caf7a24433aa898337dd9d35c658cdcb` |
| `src/media.rs` | `8c94edf268d725ec3994ad184e7ab9cfb0b2a4dd2afe70b745fb8378f366aadf` |
| `src/order.rs` | `8bfc52520dae6dfecc68f429fb965fde088e9d0d035d590e041f71e8348d6f2b` |
| `src/picture.rs` | `9ef0430a53028c96536483bd72a72e553d2c6463ce56740ae5101bcd5851dd7d` |
| `src/plan.py` | `25e4ff3415aecea1db465617b6910304a15b43715befae71ed6db1392137dbb1` |
| `src/renderer.rs` | `cce4ff167a5cc24ff38a05da1ab7355a2d1a250f3fe14cd33c4e51c50129b609` |
| `src/repeats.rs` | `4d008fe42a231e316acfe69bf545349101873b473c3b070539e19f50b68c625d` |
| `src/script.rs` | `c8be8d39f881eb294ffaa7ea14a0e0c9341479669d39e678fc60fbc79cfbb13f` |
| `src/story.rs` | `39e9d2edc3c3ab97d55e8cbdf8ea3ce03f1b233c2b350cdafc7c9b40ffbd309d` |
| `src/titles.rs` | `d539ef64f5fc30ecb36bb93d1580d60fd7b14a846429d4a419946de4ce642360` |
| `src/watch.rs` | `c4c6473f5d0567946d5f78c18efbe81eb428d4c43deff3f3794b15281047a58c` |
| `src/words.rs` | `75fa313030aac9e2ff3b4250437734147ae3d0be550ea595016c36191ef01e27` |
| `tests/common/mod.rs` | `a0db3a4273d9f68e981e8aaf38bf77248994dbd263caa19f26c3785eef60306b` |
| `tests/common/stage.rs` | `d8555ed4f1ccdbc84767b25d42ece58a8ef48bef2f4213992bf163c77be8b5b6` |
| `tests/faults.rs` | `fa6373f22b6fc021f1b24a3c84d6f9a4cddee7fde5123288d10631e17131f37b` |
| `tests/fixes.rs` | `c4d805e7d0e708ac30e0e565b060db69e0d0d2a70c25b6d99359f1a65da50350` |
| `tests/frame.rs` | `5d7d9c23e8b791d8c6a54f126f83dfb746864dd00b224f572fd5e67045b80150` |
| `tests/movie.rs` | `b0bfa9b229a6a99f59c63b9e9dfe965a148679a993108da3371203a25f7eb1d8` |
| `tests/quiet.rs` | `45b4602e41b2e0fed98555c7ddff1f51b720d9deef2fa904bbee7ae8c6ad880f` |
| `tests/room.py` | `b30c7be656d2b90680d01c53ae52eb2a6ca6ed02e351c2b00467b3b01cfc4e8c` |
| `tests/story.rs` | `4c2a3d6a6a8d94f47e7f6d39fbc09a42b88b9bedd292db99f65503e5e330abb0` |
| `tests/text.rs` | `70fd71788656ef393c304ef8326553308b09903447e62f1f94c05e208e3d00a7` |

## media-assemble

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `da8b4b895e209eef9e8bbc187aa19ab96492c5fdfbd8daf36aaf2ed8cec778a1` |
| `Cargo.toml` | `d9100cbadbc299dac518ac6f269edf75268d9475c0a944702751db23fd6c6211` |
| `src/highlights.rs` | `ec286f682242ab1f6fb764c87635c0ebbbecb3ce7bd8379e78387a4e4c8e703b` |
| `src/input.rs` | `de0b52a5dd250f55c0abd201d9901be9b95c0d7b0c7df65c52f861c3fb7017dd` |
| `src/lib.rs` | `4ff5dde045577ad2173ee154f470e76ea1a6e68d9e0edf93f21f7d3d1c3c20b3` |
| `src/main.rs` | `a3b55cb088627fc55382f6d3fff31d71d2559913a5ff1eb884e185d7a5136352` |
| `src/media.rs` | `7fd7a4708770d6275a632e1180ca1b1a409cc70ddb820b7c9b8852cb2b23b36c` |
| `src/multicam.rs` | `30038880331911c122cd621b31bc772811056e7e1fac68b3876ca57f9026989b` |
| `src/script.rs` | `50d9d74d7b34e65ed26694839989431a331437a14713c5c238ebbf59696dec4c` |
| `src/selects.rs` | `039169bf4a583426aec88376270660c6b551f0df01445a0c11fb6fe45fb9a6e4` |
| `src/social.rs` | `bc63081044d55675e469c2f2fc0534c9cbd98d6f64468c68d7fc99affac66dcf` |
| `src/text.rs` | `f2840c5f4243b472740950726055a236507bd616213f39939c926cd3812c62f1` |
| `src/timeline.rs` | `969b0ae12aa5126eddf1656496c7d61ffcf65e5aaabda5ba5310ea69e3b59f55` |
| `tests/common/mod.rs` | `7d045aae9db21fb2a2f5b31d64d66b060def7eb0dc59f20914d2e386b9c3c44f` |
| `tests/copies.rs` | `bc4ec0e215c00abefa0a70cf0ba9430684aa9e5df6471b72e6f0cca6b44943bf` |
| `tests/data/fresh.txt` | `caa1e5e603f5261c04f7200e493ad19c6fb25ea2361c5e19717252d50eea9a9d` |
| `tests/data/interview.txt` | `0142c324f53e640b02090e53441353fbd358e06bd580344d6be42e23047eafe9` |
| `tests/data/podcast.txt` | `32cc6c0aa44d14dab53ee3841fed35ec8f0dfefb2eb474e667c23c9549d10582` |
| `tests/data/social_baker.txt` | `3cbe6813dbeb5cccd40d6a2f741b64361ae0eb72fbb66e53352d2f24addfc3eb` |
| `tests/data/social_bakery.txt` | `3b354faedfeb1d845c04ccd774050e274dcd6b6807e7196c2532d786419d6f19` |
| `tests/data/social_chat.txt` | `5c6dcd6306b722db8328f30fd116dde5d8ad9fe403dfb0fd4a4ae222545db036` |
| `tests/data/social_orchard.txt` | `9567c075ffa3ac0fe7a1d4eb1e0eb91562360d9a66b54f23a359645056e190d7` |
| `tests/data/social_panel.txt` | `4bf885177536f1e8b785751ff3bbeae67c6b13f68d28dad858b64c1babf0a2b2` |
| `tests/data/social_smalltalk.txt` | `f4ad3a18e41ce42c5f03d562af04f1a03728b6e2bd5754c1d6823945f83411c8` |
| `tests/data/social_solo.txt` | `7985ae91c1f7d5bef9fee37656086a4acab5fe54edbf09e426408e5e13fe3921` |
| `tests/data/social_tram.txt` | `afd0c56ac1cf102a83ead4174de21f349a7e5c690fff86c5dc82ed8049fe7fbc` |
| `tests/data/stream.txt` | `5794ac3ef67f274bc8c9826fab91870faeea480cc2e6f22dcecaf868ec05cf86` |
| `tests/data/unseen.txt` | `16ff18a17c64e7d3c461295a66e9da3bafe7615bcbc102995fbe3e78641dba5c` |
| `tests/highlights.rs` | `8304d3a88afbdeb2c38216bc4df324f8d3f41ed606ad45f47f8ad6447a47b62e` |
| `tests/multicam.rs` | `7c7280d08709d3108f2e7cb5c4d3dc851fd45f499b36a3c08b4eeb63643451be` |
| `tests/odd.rs` | `ddfc64f36f1a552d79c060e6cdad42782abb07bd352f0f0f3d40fe81088bf48f` |
| `tests/script.rs` | `69f9ab7d050dc1eee8210516a3c98255394425f7cd56d0093859c186c82822b9` |
| `tests/selects.rs` | `682e5f1304605fc21ed43f43e2d1528235cae1730eddb38c30c67bc509e926c4` |
| `tests/social.rs` | `2a966bacd869fc1c6d6993a4733100f6ac8a24cfd5afcbd57af193bbed7fd1f4` |
| `tests/speed.rs` | `d65d0080b17ede71737d6136c563f5237786ee7e412279ffbda67ac46e7c3490` |

## media-notes

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `403fcd63c7e701a6c3094a837648c2b3b85ae7a4bb46d8c7e8b1c28d21682336` |
| `Cargo.toml` | `a10d3a688518d45f75c802c02e5b3eae9b8f03a1acfcc5be75c493724cee3823` |
| `src/alone.rs` | `a4a158e060fe6a54a01811b7332d6bca8f3092695bc938d5702ff127e56e0572` |
| `src/apply.rs` | `499727835e1cca0a625ebdc6a9bca361a81c43800f41e1ac57af17aec6aba932` |
| `src/cancel.rs` | `be95842ad87c55c79b1bc8f48a3bc1ad6870051a625330c430668d298d7d8ddb` |
| `src/conflicts.rs` | `1d64f7a231b86d10a6414f4c309b55d2c1c696b47af2e373d6682adcc4805b4e` |
| `src/doubt.rs` | `c29c85b6e60e305d7d4279dae2e8790e63ca5fb586ff9eb857047813ea7fd312` |
| `src/facts.rs` | `ff89433e141df4cdec8d51920bedf20af49ab9d40feb83c9c3b6960a58639303` |
| `src/follow.rs` | `30bfaedca1e206fad18b79f102e07fd271b66e7c6f3d61e5661af0905ac4f98a` |
| `src/lib.rs` | `d584b234ab8c9f40f9e317d01fefafb25098cfa5231b954a3b9e84de3f5e400e` |
| `src/main.rs` | `4f01877e0de6eb84b803d2f4f8cc7d096ef0527a244efdbf3713f907d9c9fbb1` |
| `src/movie.rs` | `4395f27b1196298cdaecb5c1f0d6655591b14652e0f7ad2e27879b90ed99a3a2` |
| `src/propose.rs` | `400a1844990a9dd157e510a82b2a7644d3122085ff7f4d3472f70e4866f0c76c` |
| `src/read.rs` | `14075763e2b911a7188945379b7f31cc1f746bf6c2537368de4b245713f9681c` |
| `src/rules.rs` | `2754fb6f61315c35b9fe3c87f578b0ce82d78aacac2bd9fdfa8fa06d9b128e94` |
| `src/text.rs` | `ace2402ffee736f0f25585b9d09cb80d04dbfd3f5374ed5ff94014314e74af0c` |
| `src/time.rs` | `8f487f6d18cb26a4e407fa99df57930229433bab4a43cbe7d1765dc84f673065` |
| `tests/accuracy.rs` | `28c36d3afa33954e14504a005af0958b184f418d14126a7b269139a2ad2eefb5` |
| `tests/alone.rs` | `81c28c555f4d25801d01da59b8fd754e18b53776dce2be6b14b58f8d4f1ab02f` |
| `tests/common/mod.rs` | `ebaccf5f0ff6d992ae3e0ce3b7beef553110cfd6cca4854becd29e0bdc343a12` |
| `tests/notes/blind.txt` | `bf7c48f3f7d79334d2f36e1853fdfa6ecf5120560c94248aba5e02fa6cd7919e` |
| `tests/notes/cancels.txt` | `fb68521630988468f4a17799843a135f08e349f558c6451ce3666a5c10ec9906` |
| `tests/notes/cancels2.txt` | `be76291a1889a575742d801ef4c37b236ec5bee689744f54908873a377cebb05` |
| `tests/notes/cancels3.txt` | `6b17f08e7e043bde78df5704c30efea25904146497d20624f9aa91304869c325` |
| `tests/notes/cancels4.txt` | `8655f5e84bb040fccad2541ea7bb1d048082bd827408bd9df083c52721cf8ff8` |
| `tests/notes/cancels5.txt` | `71f0dda98d22420b526ac8ce8c3393d467b502ac6b8ca7d787fa79efabcd9fb8` |
| `tests/notes/careful.txt` | `5cc9a201daad7c3d1cc803ac51ed7ab778d6dea0fcae89f1d54c6a81082a27cf` |
| `tests/notes/careful2.txt` | `741186c8857475240ff045f25ba348dad48c6404d28649d88816defe282a0cd0` |
| `tests/notes/careful3.txt` | `c7a3a07257ba1b3600b73e30d6e361b1f06573026754a61a5645000654c33deb` |
| `tests/notes/careful4.txt` | `d14731dc4b933b3eba9a705a04fbc38ff44f56d6b3633270a3ef5ae27bc10571` |
| `tests/notes/careful5.txt` | `2e6edf1beafdfd4bb5c8a6f2e74d102495b7e17e540cc43d87d547254eed84d2` |
| `tests/notes/careful6.txt` | `88e03cdde4af50e297fb037b3be574dbecaa556301699a50b34113e8d3413bf7` |
| `tests/notes/heldout.txt` | `eeef0f54c57c7105d97c4961dda617dce8a87847bd2b525429e3d29b77eaa39f` |
| `tests/notes/levels.txt` | `72d3a3354a90eae0bede017905e797ac9e6c1d5969aab4418255d101b02ef4bc` |
| `tests/notes/ordinary.txt` | `761cdbac0a6750c395e95ccbaee545df3960367ad68a72d89e09db15858f1d17` |
| `tests/notes/ordinary2.txt` | `e86214bc7257d64238bfeca7b8b2c9f71dc1d5003b61b93e5b11b4765d1572a8` |
| `tests/notes/ordinary3.txt` | `0df05e97b60274a81660379dddcedb2de37ef877f7704088d90479a23b2f2ada` |
| `tests/notes/practice.txt` | `dac268613866fa84e1909e73195fdb14fdfeea722956823934fc68aff9f5f053` |
| `tests/notes/README.txt` | `7535c9653b02ede01b6e1d76743f78d941ef6afa899b05ae087ff4399a623dba` |
| `tests/notes/takebacks.txt` | `de944b6efdc0269a303654b04f9af54d2b9490fb8ac6b5d1c9f2031c5335e254` |
| `tests/notes/takebacks2.txt` | `bda73c64bfeb936a7e94c954d5255a6742c5dac5f8ed72febf5be5f5f2f2549f` |
| `tests/notes/takebacks3.txt` | `75f46b6e9716658c3db1fb4eb84f8b1877d6268cfb28fc175b237d4e3eecafd0` |
| `tests/notes/takebacks4.txt` | `080363ed5c0428696b2aaab92e5ce0661fb560e96ac00d271444e8ae3a8ac05d` |
| `tests/notes/takebacks5.txt` | `03dfb19f25a8c3023c145d51d32de65adf622aa505f97e27d96857b68684d911` |
| `tests/notes/twenty.txt` | `cb0b8885e30bbeb963c1afc946f5c74a8142e5cb3fbad244dbcac39c3d3a22a1` |
| `tests/production.rs` | `1aafdf978f1813a628d32c2e45afedcff1653a3e639bdf752a0067c8644b13f9` |
| `tests/reading.rs` | `56fbdf846b4108680121d8eaf6f90471c932122930d2c2b9a20d39ee900a1e0e` |
| `tests/speed.rs` | `fc73b17d4c24816a65c25e3db51b3137c47d847c354ae249e249520138cedb02` |
| `tests/time.rs` | `1749690d150b883eb4ab0efa7d18621801458c14aa78a28e3a4d74c0f40cbf77` |
| `tests/together.rs` | `3c3d8ada8f618867cc49c5aaebf7fb438297874f1e7eddd4f887e328c0f8e3dd` |
| `tests/truth.rs` | `27f86391933c5006818baf11abc354ee647bd199c64b7a3017607bd41a686653` |
| `tests/workflow.rs` | `d9975680c9b83544f0626f034ebfa6b9f0b0ff4b71eb3bf6d7dcfa05836e78d3` |

## media-master

| File | SHA-256 |
|---|---|
| `.gitignore` | `517b2c5ebb94b4ec644cc7999710d327942ee37d73168930b0c6f5f4b44bf6ae` |
| `Cargo.lock` | `3cc7ef947a76161be6d23a0b7ecc448dbc75d8edd342bc7e635411f793c00578` |
| `Cargo.toml` | `c3bd16111024a1ef9836aa720001aace4b37de83550a8467415f2c31c8960e2f` |
| `src/color.rs` | `9c960883e1f64e4edae8a50d089286637f2b3e0678ecd3408b5d63274d2fda8b` |
| `src/desk.rs` | `f1509ad13b6a6ca2820205d60fa7488cba12bbb3b304f2a2c093efc9e8312c23` |
| `src/disk.rs` | `ec4a2683f5af09d4e01c15a32b9185f61cb04cc5165ab3e9bcbde0af2b334a0a` |
| `src/frames.rs` | `1cd3bfb9be5cd062b560ec0170f8d2c3f00149519aad09adf8a75cb99a2341c4` |
| `src/inspect.rs` | `d655ceed5078b4986e3e29e0eaf42c85580e1857f942bdafbf5832d6ab5888c3` |
| `src/lib.rs` | `ac55bebe8c1d1a8ed0134b6df032b69c5f146178c4e3071f1a579f5b9606c4f3` |
| `src/main.rs` | `a3a2ee757716cb5f3637b63f9f14f97ccb19f62ca9bf2d61fa88c652151aff9a` |
| `src/master.rs` | `6c32870614332adc1adcf1b35ec476946b071fa39da460db4ce217a533d1efb0` |
| `src/options.rs` | `231d41ba1ab900f9186dbfad0dde77e7b6769a37ee1d6ef0c27fb4cdaa79df7a` |
| `src/own.rs` | `77fd5001986f2355b102c80b406f134637aef9704283722bf9e4a437ea105704` |
| `src/review.rs` | `1b3634db77569cc1f9cce86d9321590345c4b70bd0c46176dc8b7aefa07d96b9` |
| `src/sequence.rs` | `b8187f2b151d7164c78d3e1d495d0910219a33ab51082c9d70bb9a915f39e55f` |
| `src/sound.rs` | `36d869a62e3d7ca514c8b3e3558831e0f67c3afd59220bcba03662c47f202250` |
| `src/source.rs` | `21cd09632745f3fdd583da05854e207574cb817a15d419c9957e5c08c4a7ad83` |
| `src/timecode.rs` | `a51f14b112c7791fb689432c12c289e844e0bf607957cc44840532fb7be11bcc` |
| `src/verify.rs` | `3dbfbdba180427f1550fcf5b29f77f671d1b4e2b42b0c9cee65f14d17dd2f5c5` |
| `tests/color.rs` | `0035ab48f7f12c9581643e545a0e9910f7fb4fbe115feb8f4303622612705229` |
| `tests/common/mod.rs` | `f150bc36b71f4fb388830e754b62148c13430706e53d591c883fbab0baff142f` |
| `tests/delivery.rs` | `8293eb9cd4211f5381f781b0bbe1fcf5db97a4606270c65e85bcc4ec68d30341` |
| `tests/files.rs` | `24a0c029458ab903a1314184bf7f24e0a791de337379e061850823c49a334385` |
| `tests/players.py` | `a26037575cdb048317f0d31d4e6fb48d64c02ba8b24de2ad25b2bbf4054ad73b` |
| `tests/sound.rs` | `30643a6fb45b72a9638535b402e58ddfc9082c578ab53629bf16de6d36f3c2ac` |
| `tests/sources.rs` | `c0b9eb8afd3ee7ecc55eddb9f5898ffb785763f04b9fffacdcd7e49b5448ac78` |
