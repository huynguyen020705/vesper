import { Component, StrictMode, type ErrorInfo, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import "./styles/globals.css";
import { App } from "./App";
import { TaskbarIslandView } from "./components/island/TaskbarIslandView";

interface ErrorBoundaryState {
  error: Error | null;
}

class ErrorBoundary extends Component<{ children: ReactNode }, ErrorBoundaryState> {
  state: ErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error("Vesper UI render error:", error, info.componentStack);
  }

  render() {
    if (this.state.error) {
      return (
        <div className="flex h-screen w-screen items-center justify-center bg-[#0A0B0D] p-6 text-[#F3F4F6]">
          <div className="w-full max-w-md rounded-2xl border border-white/[0.1] bg-[#111317] p-6 text-center shadow-2xl">
            <h1 className="text-base font-semibold tracking-tight text-[#F3F4F6]">
              Vesper encountered a display error
            </h1>
            <p className="mt-2 break-words rounded-lg border border-white/[0.06] bg-[#0A0B0D] p-3 text-left text-xs tabular-mono text-[#F87171]">
              {this.state.error.message || String(this.state.error)}
            </p>
            <button
              type="button"
              onClick={() => window.location.reload()}
              className="mt-4 inline-flex h-8 items-center justify-center rounded-lg bg-[#818CF8] px-4 text-xs font-medium text-[#0A0B0D] hover:bg-[#A5B4FC] transition-colors"
            >
              Reload Vesper
            </button>
          </div>
        </div>
      );
    }
    return this.props.children;
  }
}

const isIslandView =
  new URLSearchParams(window.location.search).get("view") === "island";

if (isIslandView) {
  document.documentElement.classList.add("vesper-island-mode");
}

const rootEl = document.getElementById("root");
if (rootEl) {
  createRoot(rootEl).render(
    <StrictMode>
      <ErrorBoundary>
        {isIslandView ? <TaskbarIslandView /> : <App />}
      </ErrorBoundary>
    </StrictMode>,
  );
}
