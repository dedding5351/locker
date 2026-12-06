import { useQueryClient } from "@tanstack/react-query";
import { ArrowLeft } from "lucide-react";
import { toast } from "sonner";
import type { AuthStatus } from "../../lib/types";
import { credentialStoreName } from "../../lib/platform";
import { useUiStore } from "../../stores/ui-store";
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "../ui";
import { CanvasAccountAuthForm } from "./CanvasAccountAuthForm";

export function AddAccountDialog() {
  const modal = useUiStore((s) => s.addAccountModal);
  const closeAddAccountModal = useUiStore((s) => s.closeAddAccountModal);
  const cancelAddAccountModal = useUiStore((s) => s.cancelAddAccountModal);
  const openAddCoursesModal = useUiStore((s) => s.openAddCoursesModal);
  const queryClient = useQueryClient();

  if (!modal.open) return null;

  const isReconnect = modal.mode === "reconnect";
  const canReturnToCourses =
    modal.openedFromAddCourses && modal.returnToAddCourses;
  const initialUrl = modal.defaultBaseUrl
    ? modal.defaultBaseUrl.replace(/^https?:\/\//i, "")
    : "";

  function handleConnected(status: AuthStatus) {
    const accountId = status.institution?.id ?? modal.accountId;
    const label = status.institution?.displayName ?? "Canvas account";

    void queryClient.invalidateQueries({ queryKey: ["auth-accounts"] });
    void queryClient.invalidateQueries({ queryKey: ["auth-status"] });
    void queryClient.invalidateQueries({ queryKey: ["remote-courses"] });

    if (isReconnect) {
      toast.success(`Reconnected ${label}.`);
    } else {
      toast.success(
        status.institution?.userName
          ? `Connected ${label} as ${status.institution.userName}.`
          : `Connected ${label}.`,
      );
    }

    if (modal.returnToAddCourses && accountId) {
      openAddCoursesModal(accountId);
    } else {
      closeAddAccountModal();
    }
  }

  return (
    <Dialog
      open={modal.open}
      onOpenChange={(open) => {
        // Escape, overlay click, and the close button all route through the
        // cancel state machine so we return to Add Courses when opened from it.
        if (!open) cancelAddAccountModal();
      }}
    >
      <DialogContent className="max-w-lg p-6 gap-5">
        <DialogHeader className="space-y-1">
          <DialogTitle>
            {isReconnect ? "Reconnect Canvas Account" : "Add Canvas Account"}
          </DialogTitle>
          <DialogDescription>
            {isReconnect
              ? `Sign in again to refresh credentials stored in your ${credentialStoreName()}. Your archived files stay untouched.`
              : "Connect another school's Canvas account. Courses from every account stay organized in your local vault."}
          </DialogDescription>
        </DialogHeader>

        <CanvasAccountAuthForm
          key={`${modal.mode}-${modal.accountId ?? "new"}-${modal.defaultMethod}`}
          defaultBaseUrl={initialUrl}
          lockBaseUrl={isReconnect && Boolean(initialUrl)}
          defaultMethod={modal.defaultMethod}
          accountId={modal.accountId}
          ssoButtonLabel={
            isReconnect ? "Re-authenticate with SSO" : "Open School Login"
          }
          patButtonLabel={
            isReconnect ? "Update Access Token" : "Connect with Access Token"
          }
          onConnected={handleConnected}
        />

        <DialogFooter className="border-t border-border/70 pt-3.5 sm:justify-between">
          {canReturnToCourses ? (
            <Button variant="ghost" size="sm" onClick={cancelAddAccountModal}>
              <ArrowLeft className="size-3.5" />
              Back to Courses
            </Button>
          ) : (
            <span aria-hidden="true" />
          )}
          <Button variant="ghost" size="sm" onClick={cancelAddAccountModal}>
            Cancel
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
