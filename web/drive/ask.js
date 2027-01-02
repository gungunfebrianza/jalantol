"use strict";
// Questions before risky actions: `if (!await jtAsk(text)) return;`.
// Not window.confirm: in the desktop app Tauri's dialog plugin replaces it with
// one that answers later, so `if (!confirm(text))` asks nothing and never stops.
window.jtAsk = text => new Promise(resolve => {
  const say = window.jtSay || (t => t);
  const make = (tag, words, kind) => {
    const node = document.createElement(tag);
    node.textContent = words;
    if (kind) node.className = kind;
    return node;
  };
  const box = document.createElement("dialog");
  box.className = "ask";
  box.setAttribute("role", "alertdialog");
  const question = make("p", text);
  question.id = "askText";
  box.setAttribute("aria-labelledby", question.id);
  const row = make("div", "", "row");
  const no = make("button", say("Cancel"), "cancel");
  const yes = make("button", say("Continue"), "primary");
  no.type = yes.type = "button";
  row.append(no, yes);
  box.append(question, row);
  no.onclick = () => box.close("");
  yes.onclick = () => box.close("yes");
  // Escape closes it without an answer, which is a no.
  box.onclose = () => { const answer = box.returnValue === "yes"; box.remove(); resolve(answer); };
  document.body.append(box);
  box.showModal();
  no.focus();
});
// A question may name a device or a folder: a locked app shows neither.
window.__TAURI__?.event?.listen?.("jalantol:status", ({ payload }) => {
  if (payload?.locked) document.querySelector("dialog.ask")?.close("");
});
