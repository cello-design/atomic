# Atomic

The two waves and the nucleus form one mark. Keep their spacing, angle and proportions together.

| Placement | Asset |
| --- | --- |
| Large artwork and title cards | SVG/Atomic.svg |
| Icons and placements below 64 px | SVG/Atomic-compact.svg |
| Dark backgrounds | SVG/Atomic-orange.svg or SVG/Atomic-orange-display.svg |
| Single ink | SVG/Atomic-ink.svg or SVG/Atomic-paper.svg |
| macOS and Windows | Icons/Atomic.icns and Icons/Atomic.ico |
| Vector print proof | Print/Atomic.pdf or Print/Compact.pdf |

The core colors are orange `#FF5934` and navy `#13182A`. Use warm paper `#F7F5EF` for a light surface. On navy, use the orange version.

## Edit in Atomic

Open the Project folder in Atomic. The four frames share the same style tokens. The detailed mark has two wave layers, two dotted rings and a nucleus. Select a frame to export just that version. The Versions tab retains the original artwork.

## Deliver to Slate

Keep the SVG as the editable master. For a full-resolution overlay, use the transparent PNG at the right size. When you add a shader, export the frame as PNG for stills or ProRes 4444 MOV for motion with transparency. Keep the project and its style file together.

## Use in a Kit app

Copy the component you need from Kit into a React app with `@cello-kit/tokens`. Atomic keeps its brand colors by default. To follow the host app’s semantic color roles, set `useKitColors` on the component.

```tsx
import Atomic from "./Atomic"
import Compact from "./Compact"

<Atomic width={180} height={180} aria-label="Atomic" />
<Compact width={24} height={24} aria-label="Atomic" />
```

Kit/tokens.json carries the primitive, semantic and component aliases plus typography, motion, shader and lighting values. Kit/style.json carries the two Atomic modes. Open Design system.html locally to inspect the components and contrast checks.
