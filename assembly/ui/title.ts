import {
  ALIGN_CENTER,
  BACKGROUND_BAR,
  COLOR_ACCENT,
  COLOR_DIM,
  SIZE_LARGE,
  SIZE_SMALL,
  STRETCH_MAIN,
} from '../abi/node';
import { link, row, text, Widget } from './tree';

/// The shared title line every demo's root carries: a bar row (full-width
/// under a column root) with the project name (accent, large), the host's
/// name, the producer's name, the caller's `extra` children (the desktop's
/// window count and key legend), and the repo link (accent, small, `linkId`)
/// last — the row's trailing edge, where a stretch spacer in the extras
/// pushes it to the far right. The row takes `rowId` because a container
/// with children must have an id. `host` is the world's `host-name`;
/// `producer` is this build's language.
export function title_line(
  rowId: i32,
  host: string,
  producer: string,
  linkId: i32,
  extra: Widget[],
): Widget {
  const kids: Widget[] = [];
  kids.push(text('waui', COLOR_ACCENT, SIZE_LARGE));
  kids.push(text(host, COLOR_DIM, SIZE_SMALL));
  kids.push(text(producer, COLOR_DIM, SIZE_SMALL));
  for (let i = 0; i < extra.length; i++) kids.push(extra[i]);
  kids.push(
    link('GitHub', 'https://github.com/mikestaas/waui', COLOR_ACCENT, SIZE_SMALL).id(linkId),
  );
  return row(kids)
    .id(rowId)
    .align(ALIGN_CENTER)
    .stretch(STRETCH_MAIN)
    .background(BACKGROUND_BAR)
    .gap(12)
    .padding(16);
}
