# Seedance

ByteDance's Seedance models through BytePlus ModelArk. Written from its public documentation, read on December 21 and 22, 2026. No request has been sent to BytePlus.

You need a ModelArk API key: https://ai.byteplus.com/ark/region:ap-southeast-1/apiKey. Turn on each model in your account before you use it.

## Before you can turn on a model

BytePlus lets you turn on 2.6, the 2.5 series and the 2.0 series, which is every model in this plugin, only when you have **one** of these:

- a BytePlus balance above USD 30,
- an AI savings plan of USD 30 or more, with some of it left, or
- a resource pack for that model, with some of it left.

This is BytePlus's rule, not Studio's, and Studio cannot check it. Look at "Model activation" on https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api before you add money. Read on December 22, 2026.

## Prices

BytePlus charges by tokens: width x height x 24 frames x seconds / 1024. Studio uses the largest shape of each size, so its estimate is never low for the published sizes. The rates are from https://docs.byteplus.com/en/docs/modelark/model-pricing, in US dollars for a million tokens, without video as input.

| Model | 480p | 720p | 1080p | 4k |
|---|---|---|---|---|
| 2.6 | | 11.70 | 12.80 | 5.20 |
| 2.5 | 10.70 | 10.70 | 11.70 | 4.70 |
| 2.5 Flash | 7.00 | 7.00 | | |
| 2.0 | 7.00 | 7.00 | 7.70 | 4.00 |
| 2.0 Fast | 5.60 | 5.60 | | |
| 2.0 Mini | 3.50 | 3.50 | | |

Example: 1080p on 2.6 is at most 2,086,876 pixels, so 2,086,876 x 24 / 1024 x 12.80 / 1,000,000 = $0.626063 a second.

**Cancelling** works only while a clip waits in line. The same call deletes the record of a finished clip, so Studio checks first.

## Where finished clips are

BytePlus's documentation does not say which host finished clips are downloaded from. One example answer shows `ark-content-generation-ap-southeast-1.tos-ap-southeast-1.volces.com`, and nothing says that it is always this one. When a clip is ready, Studio shows you its address and downloads the clip after you allow that. Your key is not sent there. You allow each host once for this plugin, and you can take it back in Models.

A link works for 24 hours, and with 2.5 and 2.6 for at most 100 downloads. A task number works for 7 days. What BytePlus answers after that is not documented.

## What a clip really costs

An answer about a finished clip says how many tokens it used. Studio shows them and asks you what they cost: tokens x the rate above / 1,000,000. It starts no other paid clip with this connection until you answer.

BytePlus says that only a finished clip is charged, and that a clip that fails or that its content rules stop is free. Studio does not take this for a bill, and counts your estimate for such a clip.

## When an answer is lost

No way was found to send a number of Studio's own with a request, so Studio cannot look for a clip when the answer is lost. It never sends a request again by itself. Look at your usage page before you make the clip again.

## Pages read

All under https://docs.byteplus.com/en/docs/modelark/ : `create-video-generation-task-api`, `get-video-generation-task-api`, `list-video-generation-tasks-api`, `cancel-or-delete-video-generation-tasks-api`, `model-pricing`, `error-codes`, `base-url-and-authentication`. On December 23, 2026 also https://docs.byteplus.com/docs/en/modelark/video-generation-tutorial.md.

## Limits

Pictures are 300 to 6,000 on each side. When BytePlus answers `QuotaExceeded`, too many clips may be waiting in your account. Studio tells you and does not send the request again by itself.

## Left out

- Seedance 2.6 Flash, video and sound as references, and turning a draft into a full clip.
- More than 9 references. 2.6 and 2.5 take up to 30, but the whole request must stay under 64 MB.
- How to point at one reference in the text. The documentation read did not confirm it, so the pictures are sent in order without names.
