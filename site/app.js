"use strict";

function wireDemo() {
  const result = document.querySelector("#demo-result");
  const toggle = document.querySelector("#demo-toggle");
  const operator = document.querySelector("#operator");
  const table = document.querySelector(".demo-cases");
  const modules = JSON.parse(document.querySelector("#deadline-demo").textContent);
  function load(encoded) {
    const bytes = Uint8Array.from(atob(encoded), (c) => c.charCodeAt(0));
    return new WebAssembly.Instance(new WebAssembly.Module(bytes)).exports.is_fresh;
  }
  try {
    const before = load(modules.before);
    const after = load(modules.after);
    function run(fixed) {
      const isFresh = fixed ? after : before;
      const cases = [[-1, true], [0, false], [1, false]];
      let passed = 0;
      table.tBodies[0].replaceChildren();
      for (const [now, expected] of cases) {
        const actual = isFresh(BigInt(now), BigInt(0)) === 1;
        const success = actual === expected;
        if (success) passed++;
        const row = table.tBodies[0].insertRow();
        for (const value of [now, expected, actual, success ? "Pass" : "Fail"]) {
          row.insertCell().textContent = String(value);
        }
        row.className = success ? "passed" : "failed";
      }
      operator.textContent = fixed ? "<" : "<=";
      operator.classList.toggle("fixed", fixed);
      result.textContent = passed === cases.length
        ? "3/3 passed · expired at 0"
        : passed + "/3 passed · failed at 0";
      toggle.textContent = fixed ? "Restore bug" : "Apply fix & rerun";
      toggle.onclick = () => run(!fixed);
    }
    run(false);
    table.hidden = toggle.hidden = false;
  } catch {
    result.textContent = "WebAssembly unavailable. Follow the CLI example below.";
  }
}
wireDemo();

const workflow = {
  context: {
    code: document.querySelector("#workflow-code").textContent,
    note: document.querySelector("#workflow-note").textContent,
  },
  check: {
    code: "$ keel test examples/counterexample.keel --affected-by is_fresh --engine both --value 0 --trace --json\n\nFAILED  expired values are never fresh\nInput   deadline = 0\nTrace   call is_fresh → return → assert fail\nEngines agree on assertion_failure",
    note: "The unchanged property calls is_fresh(deadline, deadline). Replay one specific input to see the reference trace. The native engine checks the same boundary.",
  },
  edit: {
    code: '$ keel edit examples/counterexample.keel --request edit.json --json\n\n{\n  "base_revision": "COPY_FROM_INSPECT",\n  "target": "fn:is_fresh",\n  "operation": "replace_body",\n  "source": "{ return now < deadline }",\n  "run": "affected_checks_and_tests"\n}\n\n$ keel test examples/counterexample.keel --engine both',
    note: "Save this JSON with the current revision as edit.json. Keel checks the candidate and runs all native tests before writing it. The last command rechecks both engines with fresh cases.",
  },
};
function wireTabs(container, onSelect) {
  const tabs = [...container.querySelectorAll('[role="tab"]')];
  const select = (tab) => {
    tabs.forEach((item) => {
      const active = item === tab;
      item.setAttribute("aria-selected", String(active));
      item.tabIndex = active ? 0 : -1;
    });
    onSelect(tab);
  };
  tabs.forEach((tab, index) => {
    tab.addEventListener("click", () => select(tab));
    tab.addEventListener("keydown", (event) => {
      let next;
      if (event.key === "Home") next = 0;
      else if (event.key === "End") next = tabs.length - 1;
      else if (["ArrowRight", "ArrowDown"].includes(event.key))
        next = (index + 1) % tabs.length;
      else if (["ArrowLeft", "ArrowUp"].includes(event.key))
        next = (index - 1 + tabs.length) % tabs.length;
      if (next !== undefined) {
        event.preventDefault();
        select(tabs[next]);
        tabs[next].focus();
      }
    });
  });
}
wireTabs(document.querySelector(".steps"), (tab) => {
  const step = workflow[tab.dataset.step];
  document.querySelector("#workflow-code").textContent = step.code;
  document.querySelector("#workflow-note").textContent = step.note;
  document
    .querySelector("#workflow-panel")
    .setAttribute("aria-labelledby", tab.id);
});
const measurements = JSON.parse(
  document.querySelector("#benchmark-data").textContent,
);
const metricSelect = document.querySelector("#metric");
const metricLabels = {
  check: {
    title: "CLI check",
    note: "Fresh compiler processes with warm OS caches, after a function-body edit. C provides fewer static guarantees; Rust supports a much broader language.",
  },
  build: {
    title: "Edited build",
    note: "A full build after a function-body edit, with warm OS caches and a fresh compiler process. This does not measure declaration-level incremental compilation.",
  },
  runtime: {
    title: "Native execution",
    note: "A bounded integer-recurrence microbenchmark including process startup. The programs check an independently calculated result; this is not general application throughput.",
  },
  size: {
    title: "Minimal stripped executable",
    note: "A minimal program after stripping. This is a single binary-size observation per language, not a typical application size or a repeated timing measurement.",
  },
};
function updateChart() {
  const key = metricSelect.value;
  const size = key === "size";
  const percentile = document.querySelector(
    'input[name="percentile"]:checked',
  ).value;
  const values = measurements.languages.map((lang) =>
    size ? lang.size / 1024 : lang[key][percentile],
  );
  const max = Math.max(...values);
  document.querySelector("#chart-title").textContent = metricLabels[key].title;
  document.querySelector("#chart-description").textContent =
    metricLabels[key].note;
  document.querySelector("#chart-unit").textContent = size
    ? "KiB · lower is smaller"
    : "Milliseconds · lower is better";
  document.querySelector("#value-heading").textContent = size
    ? "Size (KiB)"
    : `${percentile === "p50" ? "Median" : "P95"} (ms)`;
  document.querySelector("#percentiles").disabled = size;
  document.querySelectorAll("#chart-rows tr").forEach((row, index) => {
    row.querySelector(".bar").style.width = `${(values[index] / max) * 100}%`;
    row.querySelector(".chart-value").textContent = values[index].toFixed(
      size ? 1 : 2,
    );
  });
}
metricSelect.addEventListener("change", updateChart);
document
  .querySelectorAll('input[name="percentile"]')
  .forEach((input) => input.addEventListener("change", updateChart));
const downloadInstall = `curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/jakecyr/keel/master/scripts/install.sh | bash
export PATH="$HOME/.local/bin:$PATH"
keel doctor`;
const releaseNote = "The latest release may predate the features on this page. ";
const installMethods = {
  macos: {
    code: downloadInstall,
    note: releaseNote + "Requires macOS 15+ and a C compiler. Run `xcode-select --install` if needed. Add the PATH line to ~/.zshrc for new terminals.",
  },
  linux: {
    code: downloadInstall,
    note: releaseNote + "Requires x86_64 with glibc 2.35+ or ARM64 with glibc 2.39+. On Debian/Ubuntu, install a C compiler with `sudo apt-get install build-essential`. Add the PATH line to ~/.bashrc or ~/.zshrc. Alpine/musl is not supported.",
  },
  source: {
    code: document.querySelector("#install-code").textContent,
    note: document.querySelector("#install-note").textContent,
  },
};
wireTabs(document.querySelector(".install-tabs"), (tab) => {
  const method = installMethods[tab.dataset.install];
  document.querySelector("#install-code").textContent = method.code;
  document.querySelector("#install-note").textContent = method.note;
  document
    .querySelector("#install-panel")
    .setAttribute("aria-labelledby", tab.id);
});
document.querySelectorAll("[data-copy]").forEach((button) =>
  button.addEventListener("click", async () => {
    const code = document.getElementById(button.dataset.copy);
    try {
      await navigator.clipboard.writeText(code.textContent);
      button.textContent = "Copied";
      document.querySelector("#copy-status").textContent =
        `${button.getAttribute("aria-label").replace(/^Copy /, "")} copied.`;
      setTimeout(() => {
        button.textContent = "Copy";
      }, 2000);
    } catch {
      const range = document.createRange();
      range.selectNodeContents(code);
      const selection = window.getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      document.querySelector("#copy-status").textContent =
        "Clipboard unavailable. The text is selected; use your usual copy shortcut.";
    }
  }),
);
if (
  "IntersectionObserver" in window &&
  !window.matchMedia("(prefers-reduced-motion: reduce)").matches
) {
  const observer = new IntersectionObserver(
    (entries) =>
      entries.forEach((entry) => {
        if (entry.isIntersecting) {
          entry.target.classList.add("reveal");
          observer.unobserve(entry.target);
        }
      }),
    { threshold: 0.12 },
  );
  document
    .querySelectorAll(".section-head,.features article,.example,.setup-step")
    .forEach((element) => observer.observe(element));
}
