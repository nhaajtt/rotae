// Everything that is not the wheel: install, the film, the form.
import { lang, say, onLang } from "./lang.js";
import "./stage.js";

const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
const $ = (id) => document.getElementById(id);

// Which computer is this?
const agent = navigator.userAgent;
const phone = /Android|iPhone|iPad/.test(agent) || (/Mac/.test(agent) && navigator.maxTouchPoints > 1);
const mine = phone ? "" : /Win/.test(agent) ? "win" : /Mac/.test(agent) ? "mac" : /Linux|X11/.test(agent) ? "linux" : "";
const NAMES = { win: "Windows", mac: "Mac", linux: "Linux" };
let chosen = mine || "win", odd = "";
navigator.userAgentData?.getHighEntropyValues?.(["architecture"]).then(({ architecture }) => {
  if ((mine === "mac" && architecture === "x86") || (mine === "linux" && architecture === "arm")) odd = mine;
  choose();
}).catch(() => {});
function choose() {
  for (const button of document.querySelectorAll("[data-os]")) button.setAttribute("aria-pressed", String(button.dataset.os === chosen));
  for (const way of document.querySelectorAll(".way")) way.hidden = way.dataset.for !== chosen;
  $("picked").textContent = chosen !== mine ? ""
    : odd === "mac" ? say("This Mac seems to have an Intel chip. Rotae for Mac needs Apple silicon, M1 or later.", "Máy Mac này có vẻ dùng chip Intel, còn Rotae cho Mac cần chip Apple, M1 trở lên.")
    : odd === "linux" ? say("This computer seems to have an ARM chip. The Linux version is x86-64 only for now.", "Máy này có vẻ dùng chip ARM, còn bản Linux hiện chỉ có cho x86-64.")
    : say(`Picked for this computer: ${NAMES[mine]}.`, `Đã chọn sẵn cho máy này: ${NAMES[mine]}.`);
  $("line").textContent = chosen === "win" ? "irm https://rotae.nhaajt.com/install.ps1 | iex" : "curl -fsSL https://rotae.nhaajt.com/install.sh | sh";
  $("how").textContent = phone ? say("One command installs it on Windows, Mac or Linux.", "Một dòng lệnh là cài xong, trên Windows, Mac hoặc Linux.")
    : chosen === "win" ? say("Paste it into PowerShell and press Enter. It installs everything.", "Dán vào PowerShell rồi nhấn Enter. Nó cài trọn bộ.")
    : say("Paste it into Terminal and press Enter. It installs everything.", "Dán vào Terminal rồi nhấn Enter. Nó cài trọn bộ.");
}
onLang(choose);
for (const button of document.querySelectorAll("[data-os]")) button.addEventListener("click", () => { chosen = button.dataset.os; choose(); });

let version = "";
fetch("https://api.github.com/repos/nhaajtt/rotae/releases/latest")
  .then((r) => (r.ok ? r.json() : null))
  .then((release) => {
    if (!release) return;
    version = `v${release.tag_name.replace(/^v/, "")}`;
    $("version").textContent = `${version}.`;
  })
  .catch(() => {});

for (const button of document.querySelectorAll(".copy")) {
  let wait = 0;
  const label = () => { button.textContent = wait ? say("Copied", "Đã chép") : say("Copy", "Sao chép"); };
  onLang(label);
  button.addEventListener("click", async () => {
    const code = button.previousElementSibling;
    try { await navigator.clipboard.writeText(code.textContent); } catch { getSelection().selectAllChildren(code); return; }
    clearTimeout(wait);
    wait = setTimeout(() => { wait = 0; label(); }, 1800);
    label();
  });
}
for (const button of document.querySelectorAll(".share")) button.addEventListener("click", async () => {
  const url = "https://rotae.nhaajt.com/";
  try {
    if (navigator.share) await navigator.share({ title: "Rotae", url });
    else { await navigator.clipboard.writeText(url); $("shared").textContent = say("Link copied.", "Đã chép link."); }
  } catch (error) {
    if (error.name !== "AbortError") $("shared").textContent = "rotae.nhaajt.com";
  }
});

if (!still) {
  const play = new IntersectionObserver((entries) => {
    for (const { isIntersecting, target } of entries) if (isIntersecting) target.play().catch(() => {}); else target.pause();
  }, { threshold: 0.35 });
  for (const film of document.querySelectorAll(".film video")) play.observe(film);
}

const form = $("form");
form.addEventListener("submit", async (event) => {
  event.preventDefault();
  const send = $("send"), note = $("note");
  send.disabled = true;
  note.textContent = say("Sending.", "Đang gửi.");
  let answer = say("That did not go through. Try again in a while.", "Chưa gửi được. Bạn thử lại sau nhé.");
  try {
    const reply = await fetch("/api/feedback", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ text: $("words").value, contact: $("contact").value, language: lang(), version }),
    });
    if (reply.ok) { answer = say("Sent. Thank you.", "Đã gửi. Cảm ơn bạn."); form.reset(); }
    else if (reply.status === 429) answer = say("That is enough for today. Thank you.", "Hôm nay như vậy là đủ rồi. Cảm ơn bạn.");
  } catch {}
  note.textContent = answer;
  send.disabled = false;
});

// Headings, words and pictures rise as they come in. Nothing is hidden if this never runs.
if (!still) {
  const rise = new IntersectionObserver((entries) => {
    let i = 0;
    for (const { isIntersecting, target } of entries) if (isIntersecting) { target.style.transitionDelay = `${Math.min(i++, 5) * 70}ms`; target.classList.add("in"); rise.unobserve(target); }
  }, { rootMargin: "0px 0px -7% 0px" });
  document.querySelectorAll("main > section:not(.stage) :is(h2, .say > p, .which, video, figure, dl > div, details, .pick, .one, .way > div), form > *, .credits p").forEach((el) => { el.classList.add("rise"); rise.observe(el); });
}
