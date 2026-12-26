# MiniMax

Written from MiniMax's public API documentation, read on December 21 and 22, 2026. No request has been sent to MiniMax.

You need an API key from https://platform.minimax.io/user-center/basic-information/interface-key

## Models and prices

US dollars for each second, from https://platform.minimax.io/docs/guides/pricing-paygo

| Model | 480p | 720p (MiniMax 768P) | 1080p | 1440p (MiniMax 2K) |
|---|---|---|---|---|
| H3 | 0.038 | 0.08 | | 0.13 |
| H3 Highspeed | 0.04 | 0.06 | | |
| H3 Lite | 0.025 | 0.04 | | |
| H3 Max | 0.05 | 0.08 | 0.16 | |
| H3 Max Turbo | 0.025 | 0.04 | 0.08 | |
| H3 Max Turbo with references | 0.05 | 0.08 | 0.08 | |

MiniMax takes up to 9 reference pictures and charges for those after the first 5, or the first 2 with H3 Max and Max Turbo. The plugin format has no price for extra pictures, so Studio sends only the free ones.

**Who runs them:** MiniMax names fal as the provider of H3 Max and H3 Max Turbo, and RunningHub as the provider of H3 at 480p. Your text and pictures may reach those companies. To avoid this, choose H3 at 720p or 1440p, H3 Highspeed or H3 Lite.

**Cancelling** works only while a clip waits in line. The same call deletes a finished clip, so Studio checks first.

Pictures are 256 to 5,760 on each side.

## Where finished clips are

The host that finished clips are downloaded from was found only in example answers, which show `cdn.hailuoai.com` and `video-product.cdn.minimax.io`. Nothing was found that says it is always one of these. When a clip is ready, Studio shows you its address and downloads the clip after you allow that. Your key is not sent there. You allow each host once for this plugin, and you can take it back in Models.

## When an answer is lost

This plugin has no search for a clip whose number never arrived, so Studio cannot look for one when the answer is lost. MiniMax may still make the clip and charge for it. Studio never sends a request again by itself.

Your estimate counts for the day on which the clip was sent, for good. It also counts on each later day until you tell Studio what the clip cost. The usage page of your MiniMax account shows that. The charge can come late, so an empty page proves nothing for about two hours after the clip was sent. Making the shot again can cost twice.

## Pages read

- https://platform.minimax.io/docs/api-reference/video-generation-v2-create and the pages for checking, listing and cancelling beside it
- https://platform.minimax.io/docs/guides/pricing-paygo

## Left out

Video and sound as references, the older Hailuo models, and MiniMax-H3-MG and MiniMax-H3-NC, for which MiniMax names MachGen and Nunchux AI as providers.
