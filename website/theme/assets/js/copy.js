// Copy buttons: code blocks, the page as Markdown, and the install command.
"use strict";

(function () {
  function flash(button, text) {
    const label = button.getAttribute("aria-label");
    button.classList.add("done");
    if (text) button.setAttribute("aria-label", text);
    setTimeout(function () {
      button.classList.remove("done");
      if (label) button.setAttribute("aria-label", label);
    }, 1600);
  }

  function copy(text, button) {
    if (!navigator.clipboard) return;
    navigator.clipboard.writeText(text).then(function () {
      flash(button, "Copied");
    });
  }

  document.addEventListener("click", function (event) {
    const codeButton = event.target.closest("[data-copy-code]");
    if (codeButton) {
      const code = codeButton.closest(".code").querySelector("code");
      copy(code.innerText.replace(/\n$/, ""), codeButton);
      return;
    }

    const textButton = event.target.closest("[data-copy-text]");
    if (textButton) {
      copy(textButton.getAttribute("data-copy-text"), textButton);
      return;
    }

    const pageButton = event.target.closest("[data-copy-page]");
    if (pageButton) {
      fetch(pageButton.getAttribute("data-copy-page"))
        .then(function (response) {
          return response.ok ? response.text() : Promise.reject(response.status);
        })
        .then(function (markdown) {
          copy(markdown, pageButton);
        })
        .catch(function () {});
    }
  });
})();
