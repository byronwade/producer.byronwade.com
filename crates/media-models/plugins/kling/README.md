# Kling

Written from Kling's public API documentation, read on December 21 and 22, 2026. No request has been sent to Kling, so nothing here has been tried with a real key.

You need a Kling API key: https://kling.ai/dev/api-key. It is one key, sent in the sign-in header. The address is the one Kling gives for users outside mainland China, `api-singapore.klingai.com`.

## Models and prices

Prices are in US dollars for each second of video, from https://kling.ai/document-api/pricing/base/video.

| Model | Ways | Length | Sizes | Price a second |
|---|---|---|---|---|
| 4.0 | Text, first and last picture, up to 10 references | 3 to 30 s | 720p, 1080p, 4k | 0.157, 0.235, 0.549 |
| 4.0 Flash | Text, first picture, up to 10 references | 3 to 20 s | 720p | 0.094 |
| 4.5 Preview | Text, first and last picture | 3 to 45 s | 480p, 1080p | 0.066, 0.246 |
| 3.0 Omni | Text, first and last picture, up to 7 references | 3 to 15 s | 720p, 1080p, 4k | 0.084, 0.112, 0.42, or with sound 0.112, 0.14, 0.42 |
| 3.0 | Text, first and last picture | 3 to 15 s | 720p, 1080p, 4k | 0.084, 0.112, 0.42, or with sound 0.126, 0.168, 0.42 |
| 3.0 Turbo | Text, first picture | 3 to 15 s | 720p, 1080p | 0.112, 0.14 |
| O1 | Up to 7 references, or first and last picture | 3 to 10 s, or 5 and 10 s with a picture | 720p, 1080p | 0.084, 0.112 |
| 2.6 | Text, first picture, first and last picture | 5 or 10 s | 720p, 1080p | 0.042, 0.07, or with sound at 1080p 0.14 |
| 2.5 Turbo | Text, first picture, first and last picture | 5 or 10 s | 720p, 1080p | 0.042, 0.07 |

**Extending** uses the last frame of a clip as the first frame of the next one. Studio joins them in Edit.

**Cancelling:** Kling's documentation has no call to stop a clip that was sent.

## Where finished clips are

Kling's documentation does not say which host finished clips are downloaded from. Its examples show only a placeholder for a video. When a clip is ready, Studio shows you its address and downloads the clip after you allow that. Your key is not sent there. You allow each host once for this plugin, and you can take it back in Models.

Kling clears a finished clip after 30 days and protects its link against use on other sites. Whether a plain download works has not been tried. What Kling answers for a clip that it has cleared is not documented.

## What a clip really costs

An answer about a clip has a list of charges. A `cash` row is money after any discount, in US dollars or in yuan. A `unit` row is units of a resource pack. Studio adds up the cash in the currency of your price, and asks you what the other rows cost.

- For 3.0 Omni and earlier models, the messages that Kling sends by itself name the charge in another way. Whether an answer to Studio has these rows for them is not known. If it does not, you enter the charge.
- No rule was found on whether a clip that fails, or that the content rules stop, is charged. Studio counts your estimate for it.

## When an answer is lost

Studio sends a number of its own with each request, as `external_task_id`, and looks for the clip by it. Kling's documentation gives this number for looking a clip up. It does not say that the number prevents a second charge, so Studio never sends a request again by itself. It also does not say how an answer repeats the number. If Kling does not repeat it, Studio cannot tell whether a clip is yours.

## Pages read

- Charges, links and the number for looking a clip up, read on December 23, 2026: https://kling.ai/document-api/api/video/4-0-flash/text-to-video.md, https://kling.ai/document-api/api/video/2-6/text-to-video.md, https://kling.ai/document-api/api/get-started/callbacks.md, https://kling.ai/document-api/api/get-started/error-codes.md, https://kling.ai/document-api/guides/get-started/quick-start.md and https://kling.ai/document-api/guides/protocols/service-level-agreement.md
- Sign-in and address: https://kling.ai/document-api/api/get-started/authentication
- The page for each model, and the pages for finding a task, errors and billing, all under https://kling.ai/document-api/
- O1: https://kling.ai/document-api/api/video/o1/video-omni

## Left out

Saved characters and voices, choosing a voice, motion control, lip sync, avatars, video as a reference, HDR, a picture for the middle of a clip, turning a draft into a full clip, and first picture plus references on O1. The plugin format cannot express some of these, and others need uploads.
