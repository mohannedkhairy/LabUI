import { useEffect } from "react";

// Cancellable hook for unsaved editor/draft state across SPA navigation.
export const NAVIGATION_REQUEST = "labui:before-navigate";
export function allowNavigation(): boolean {
  return window.dispatchEvent(new Event(NAVIGATION_REQUEST, { cancelable: true }));
}

export function useDraftGuard(dirty: boolean, pending: boolean, message: string) {
  useEffect(() => {
    if (!dirty && !pending) return;
    const navigate = (event: Event) => {
      if (pending || !window.confirm(message)) event.preventDefault();
    };
    const unload = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = true;
    };
    window.addEventListener(NAVIGATION_REQUEST, navigate);
    window.addEventListener("beforeunload", unload);
    return () => {
      window.removeEventListener(NAVIGATION_REQUEST, navigate);
      window.removeEventListener("beforeunload", unload);
    };
  }, [dirty, pending, message]);
}
