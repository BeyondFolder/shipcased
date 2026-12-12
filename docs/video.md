# The demo video: length, pace and narration

Who watches: customers, clients, support and sales people learning what shipped and how to use it. What the published data and guidance say (read December 2026):

- Shorter videos are finished more often: 66% of viewers finish a business video under a minute, 56% at one to two minutes, 50% at two to ten (Vidyard, 1.78 million videos, https://www.marketingprofs.com/charts/2023/49949/business-video-benchmarks-retention-rates-by-length). Videos under a minute average 52% engagement; viewers leave fastest at the start, so get to the point (Wistia, 13 million videos, https://wistia.com/blog/optimal-video-length, https://wistia.com/blog/understanding-audience-retention).
- A feature demo is short and about one feature or workflow, typically under three minutes, planned so it doesn't ramble (Loom, https://www.atlassian.com/software/loom/resources/guides/use-cases/product-demo).
- Interactive demos are finished most at 9 to 12 steps; step labels of 26 to 59 characters do best, over 60 lose 12%; a voiceover adds 14% completion (Arcade, 14 million sessions, https://www.arcade.software/post/2026-arcade-benchmarks). The top 10% of demos average 9 steps; keep marketing demos to 8 to 12 (Storylane, https://www.storylane.io/blog/learnings-from-analyzing-demo-lengths-across-9-industries).
- Show the key moments, not every detail; keep step text brief and about the benefit, and let the voice carry the rest (Supademo, https://docs.supademo.com/article/123-interactive-demos-tips).
- Narration runs at about 130 to 150 words a minute; cut words rather than speed up (https://blog.videoscribe.co/how-to-write-the-perfect-explainer-video-script, https://typecast.ai/learn/words-per-minute-voice-over-script-length/).
- Linear's and Notion's release videos: no published guidance on their length or narration was found.

Targets for shipcased's default (`--pace brisk`), for a flow of about ten steps:

- Total under a minute, about 30 to 40 seconds for two short tests of five to eight steps each.
- About 1.5 to 2 seconds per step on screen: the cursor moves in 0.45 s, typing takes 25 ms a character (at most 0.6 s), the result holds 0.35 s.
- One spoken line per section (`test.step`), not per field: 6 words for a one-step section, up to 15 for a long one (about 2.5 words a second of picture). It says what the viewer gets or can do; which button or field is used is left to the picture and the caption bar, which still shows each step's sentence (under 60 characters, as in the guide).
- Title card: the title only, about 2 to 3 seconds. Test cards: the test's name. End card: 1.5 seconds, silent. No intro paragraph, no preamble, no closing call to action.
- `--pace steady` keeps the earlier video, every step said, for training-style viewers: the first demo video, made that way, was 55 seconds against 36 now.

Voice: ElevenLabs' newest model, `eleven_v4` (September 2026), is its most natural and expressive one (https://elevenlabs.io/docs/overview/models, https://elevenlabs.io/docs/overview/capabilities/text-to-speech/eleven-v4); it has no speed or style settings. The default voice is "Chris" (`iP95p4xoKVk53GoZ742B`), a premade conversational voice every account has, chosen over George, a storyteller voice that sounded like a trailer.
