// Leave plain selectable examples on file previews and older browsers.
if (navigator.clipboard?.writeText) {
  for (const code of document.querySelectorAll(".rst-content pre > code")) {
    const button = document.createElement("button");
    const label = code.classList.contains("language-text") ? "Copy prompt" : "Copy code";
    button.type = "button";
    button.className = "copy-example";
    button.setAttribute("aria-live", "polite");
    button.textContent = label;
    let reset;
    button.addEventListener("click", async () => {
      clearTimeout(reset);
      try {
        await navigator.clipboard.writeText(code.textContent.trimEnd());
        button.textContent = "Copied";
      } catch {
        button.textContent = "Select the text to copy";
      }
      reset = setTimeout(() => { button.textContent = label; }, 2500);
    });
    code.parentElement.before(button);
  }
}
