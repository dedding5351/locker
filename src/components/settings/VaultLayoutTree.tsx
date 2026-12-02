import { FileCode2, FileText, Folder, FolderOpen } from "lucide-react";
import type { LayoutPreviewNode } from "../../lib/types";
import { cn } from "@/lib/utils";

interface VaultLayoutTreeProps {
  nodes: LayoutPreviewNode[];
  vaultRoot?: string;
  loading?: boolean;
  className?: string;
}

function TreeNodeRow({
  node,
  depth,
}: {
  node: LayoutPreviewNode;
  depth: number;
}) {
  const isPdf = node.name.toLowerCase().endsWith(".pdf");
  const isCode = /\.(c|py|rs|ts|js|csv|json)$/i.test(node.name);

  return (
    <li>
      <div
        className="flex items-center gap-1.5 py-[3px] text-xs leading-snug"
        style={{ paddingLeft: `${depth * 16}px` }}
      >
        {node.isDir ? (
          <FolderOpen className="size-3.5 shrink-0 text-primary/80" />
        ) : isCode ? (
          <FileCode2 className="size-3.5 shrink-0 text-muted-foreground" />
        ) : (
          <FileText
            className={cn(
              "size-3.5 shrink-0",
              isPdf ? "text-[var(--status-error)]/80" : "text-muted-foreground",
            )}
          />
        )}
        <span
          className={cn(
            "truncate",
            node.isDir
              ? "text-foreground font-medium"
              : "text-muted-foreground",
          )}
          title={node.relativePath}
        >
          {node.name}
          {node.isDir ? "/" : ""}
        </span>
      </div>
      {node.children.length > 0 && (
        <ul className="m-0 p-0 list-none">
          {node.children.map((child) => (
            <TreeNodeRow
              key={`${child.relativePath}-${child.isDir ? "d" : "f"}`}
              node={child}
              depth={depth + 1}
            />
          ))}
        </ul>
      )}
    </li>
  );
}

export function VaultLayoutTree({
  nodes,
  vaultRoot = "~/Documents/Locker",
  loading = false,
  className,
}: VaultLayoutTreeProps) {
  return (
    <div
      data-testid="vault-layout-tree"
      className={cn(
        "rounded-lg border border-border bg-[var(--surface-sunken)] p-3.5 overflow-auto",
        className,
      )}
    >
      <div className="flex items-center gap-1.5 text-xs font-semibold text-foreground pb-2 mb-2 border-b border-border">
        <Folder className="size-3.5 text-muted-foreground shrink-0" />
        <span className="truncate" title={vaultRoot}>
          {vaultRoot}
        </span>
      </div>
      {loading ? (
        <p className="text-xs text-muted-foreground py-2">Updating preview…</p>
      ) : nodes.length === 0 ? (
        <p className="text-xs text-muted-foreground py-2">
          No preview paths available.
        </p>
      ) : (
        <ul className="m-0 p-0 list-none space-y-0.5">
          {nodes.map((node) => (
            <TreeNodeRow
              key={`${node.relativePath}-${node.isDir ? "d" : "f"}`}
              node={node}
              depth={0}
            />
          ))}
        </ul>
      )}
    </div>
  );
}
