// The AssemblyScript twin of the Rust `component-ui` crate's `switcher`
// module: the demo switcher's trigger and dialog, shared by the demos.
//
// The switcher navigates the host to a different (host, demo, producer): the
// trigger (id 8) opens the dialog (id 30), whose three pickers — host (31),
// producer (32), demo (33) — and close button (34) drive the navigation.
// The web host and the iced/tui hosts (under wasm32) reload the page; native
// hosts ignore it.

import {
  ALIGN_CENTER,
  COLOR_ACCENT,
  COLOR_DIM,
  COLOR_NEUTRAL,
  CURSOR_POINTER,
  DIRECTION_COLUMN,
  SIZE_LARGE,
  SIZE_MEDIUM,
  SIZE_SMALL,
} from '../abi/node';
import { button, dialog as dialogBox, picker, row, text, Widget } from './tree';

/// The switcher's option lists, in the order the pickers offer them: the
/// hosts, the producers, and the demos (the desktop last).
export const HOSTS: string[] = ['web', 'tui', 'iced'];
export const PRODUCERS: string[] = ['rust', 'as', 'wat'];
export const DEMOS: string[] = ['counter', 'stopwatch', 'todo', 'desktop'];

/// The switcher's trigger (id 8): a container (the id, the hit area) around
/// an id-less "switch demo" label, with a pointer cursor. A container, not a
/// link: a link's activation is the host's, never reported, so it could not
/// open the dialog.
export function trigger(): Widget {
  return row([text('switch demo', COLOR_DIM, SIZE_SMALL)])
    .id(8)
    .align(ALIGN_CENTER)
    .cursor(CURSOR_POINTER);
}

/// The switcher dialog (id 30): a centered column over a backdrop (the host's
/// rendering), present only while open. Its title, its three pickers — host
/// (id 31), producer (id 32), demo (id 33), each under its label — and its
/// close button (id 34); the backdrop itself (id 30) closes it too. `host`,
/// `producer`, and `demo` are the current selections, 0-based. Selecting a
/// picker navigates to the chosen (host, demo, producer).
export function dialog(host: i32, producer: i32, demo: i32): Widget {
  const kids: Widget[] = [];
  kids.push(text('switch demo', COLOR_ACCENT, SIZE_LARGE));
  kids.push(text('host', COLOR_DIM, SIZE_SMALL));
  kids.push(picker(HOSTS, host, COLOR_NEUTRAL, SIZE_MEDIUM).id(31));
  kids.push(text('producer', COLOR_DIM, SIZE_SMALL));
  kids.push(picker(PRODUCERS, producer, COLOR_NEUTRAL, SIZE_MEDIUM).id(32));
  kids.push(text('demo', COLOR_DIM, SIZE_SMALL));
  kids.push(picker(DEMOS, demo, COLOR_NEUTRAL, SIZE_MEDIUM).id(33));
  kids.push(button('close', COLOR_NEUTRAL, SIZE_MEDIUM).id(34));
  return dialogBox(DIRECTION_COLUMN, ALIGN_CENTER, kids).id(30);
}
