// Clerk keeps its short-lived same-origin session cookie current while the workspace is open.
(async () => {
  const status = document.querySelector("#status");
  try {
    await window.Clerk.load({ui: {ClerkUI: window.__internal_ClerkUICtor}});
    const clerk = window.Clerk;
    const subscriber = document.documentElement.dataset.subscriber;
    if (subscriber) {
      clerk.addListener(({user}) => {
        if (user?.id !== subscriber) location.replace("/account");
      });
      return;
    }
    if (!clerk.user) {
      status.textContent = "Sign in to manage your private library.";
      clerk.mountSignIn(document.querySelector("#billing"), {routing: "hash", forceRedirectUrl: "/account",
        signUpForceRedirectUrl: "/account"});
      return;
    }
    clerk.mountUserButton(document.querySelector("#user"), {afterSignOutUrl: "/account"});
    await clerk.session.getToken({skipCache: true});
    const response = await fetch("/account/status", {cache: "no-store"});
    if (!response.ok) throw Error("Your account could not be verified. Refresh this page to try again.");
    const {paid, capacity} = await response.json();
    if (!capacity) {
      status.textContent = "All workspaces are assigned. Contact the LabUI operator for availability.";
    } else if (paid) {
      status.textContent = "Your subscription is active. Manage billing from the account menu.";
      const link = document.createElement("a");
      link.href = "/";
      link.textContent = "Open my dashboard";
      document.querySelector("#account-action").append(link);
    } else {
      status.textContent = "Choose a plan for a private library with hosted AI.";
      const choose = document.createElement("button");
      choose.textContent = "View subscription plans";
      document.querySelector("#account-action").append(choose);
      choose.onclick = async () => {
        choose.disabled = true;
        try {
          const reservation = await fetch("/account/reserve", {method: "POST"});
          if (!reservation.ok || !(await reservation.json()).capacity) throw Error("No workspace is available. Try again later.");
          status.textContent = "Your workspace is reserved for one hour while you choose a plan.";
          choose.remove();
          clerk.mountPricingTable(document.querySelector("#billing"), {for: "user", newSubscriptionRedirectUrl: "/account"});
        } catch (err) { status.textContent = err.message; choose.disabled = false; }
      };
    }
  } catch (error) {
    if (status) status.textContent = error.message || "The account service is unavailable.";
  }
})();
