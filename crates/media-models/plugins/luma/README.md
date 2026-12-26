# Luma

Luma's Ray 3.2 through its Agents API. Written from its public documentation, read on December 21 and 22, 2026. No request has been sent to Luma.

## Price not published

Luma publishes credits, not money, and what a credit costs depends on your plan. **Studio will not send a clip until you enter your own price for its length and size** on this plugin's page.

Credits from https://docs.agents.lumalabs.ai/guides/pricing/

| Length | 720p | 1080p |
|---|---|---|
| 5 seconds | 100 | 400 |
| 10 seconds | 300 | 1,200 |

A 10-second clip costs three times as much as a 5-second one, so its rate for a second is one and a half times as high. With a credit at $0.01, 720p is $0.20 a second for 5 seconds and $0.30 a second for 10.

Studio asks what one clip costs at each length and size: credits x your price for a credit. You can leave out the ones you do not use. Studio refuses a clip whose own price is missing, and it never uses the price of a shorter or smaller clip for it.

## Where finished clips are

Luma's documentation does not say which host finished clips are downloaded from. The examples in its current documentation show only placeholders. When a clip is ready, Studio shows you its address and downloads the clip after you allow that. Your key is not sent there. You allow each host once for this plugin, and you can take it back in Models.

A link works for 1 hour, and each check gives a new one.

## What a clip really costs

Luma says how many credits it charged, and can do so some time after the clip has ended. Until then the place is empty, which does not mean that the clip was free. Studio shows the credits and asks you what they cost.

Luma's rules, as its documentation gives them:

- A request that it refuses is never charged.
- A clip that ends with `content_moderated`, `generation_failed` or `output_not_found` is refunded.
- A clip that ends with `budget_exhausted` may be partly charged.

Studio does not take this for a bill, and counts your estimate in each case.

## When an answer is lost

Luma takes no number of Studio's own with a request, so Studio cannot look for a clip when the answer is lost. After one kind of error (500) Luma may still make the clip, and a second request can make a second one. Studio never sends a request again by itself. Look at your usage page before you make the clip again.

## Pages read

All under https://docs.agents.lumalabs.ai/guides/ : `videos/generation/`, `pricing/`, `error-handling/`, `usage/`, `generation-deletion/`. On December 23, 2026 also `faq/`, `model/`, `videos/migration/` and https://docs.agents.lumalabs.ai/api/resources/generations/methods/create/index.md.

## Left out

- 360p and 540p, which Studio's sizes do not include.
- Changing, extending and reframing a video, which need a video as input.
- High dynamic range and looping. Luma allows them only with some lengths and sizes, which a plugin cannot say.
- Stopping a clip that was sent. The documentation has no call for it.

First and last pictures work only with 5-second clips. Pictures can be up to 8,000 on each side and 50 MB. Studio changes them to PNG before sending.
