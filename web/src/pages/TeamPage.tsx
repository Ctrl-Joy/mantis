import { Trash2, UserPlus, Users } from "lucide-react";
import { useState } from "react";
import { useInviteMember, useMe, useMembers, useRemoveMember, useUpdateMember } from "@/api/hooks";
import type { Member, Role } from "@/api/types";
import { Avatar, TimeAgo } from "@/components/domain";
import { Button, ConfirmDialog, EmptyState, ErrorState, IconButton, InlineError, Input, Page, PageHeader, Panel, Select, SkeletonRows, Tooltip } from "@/components/ui";

const ROLES: Role[] = ["owner", "admin", "member", "viewer"];
const ROLE_INFO: Record<Role, string> = {
  owner: "Full control including billing-level settings and owners",
  admin: "Manage repositories, settings, rules and members",
  member: "Run reviews, triage findings, edit knowledge",
  viewer: "Read-only",
};

export function TeamPage() {
  const me = useMe();
  const members = useMembers();
  const invite = useInviteMember();
  const update = useUpdateMember();
  const remove = useRemoveMember();
  const [login, setLogin] = useState("");
  const [role, setRole] = useState<Role>("member");
  const [removing, setRemoving] = useState<Member | null>(null);

  const isAdmin = me.data?.role === "owner" || me.data?.role === "admin";
  const adminTip = isAdmin ? null : "Only owners and admins can manage members.";

  return (
    <>
      <PageHeader title="Team" subtitle={me.data?.org ? `Members of ${me.data.org.name}` : "Organization members"} />
      <Page>
        <Panel title="Invite member">
          <form
            className="flex flex-wrap items-center gap-2 p-3"
            onSubmit={(e) => {
              e.preventDefault();
              if (login.trim()) invite.mutate({ login: login.trim().replace(/^@/, ""), role }, { onSuccess: () => setLogin("") });
            }}
          >
            <Tooltip content={adminTip}>
              <div className="flex flex-wrap items-center gap-2">
                <Input aria-label="GitHub login" className="w-64" placeholder="GitHub login, e.g. octocat" value={login} disabled={!isAdmin} onChange={(e) => setLogin(e.target.value)} />
                <Select aria-label="Role" className="w-32" value={role} disabled={!isAdmin} onChange={(e) => setRole(e.target.value as Role)}>
                  {ROLES.filter((r) => r !== "owner").map((r) => <option key={r} value={r}>{r}</option>)}
                </Select>
                <Button type="submit" variant="primary" icon={<UserPlus className="h-4 w-4" />} disabled={!isAdmin || !login.trim()} loading={invite.isPending}>Invite</Button>
              </div>
            </Tooltip>
            <InlineError error={invite.error} />
            {invite.isSuccess && <span className="text-xs text-accent">Invited. They join on their first GitHub sign-in.</span>}
          </form>
        </Panel>
        <Panel title="Members" actions={<InlineError error={update.error} />}>
          {members.isLoading ? (
            <SkeletonRows rows={4} cols={4} />
          ) : members.error ? (
            <div className="p-3"><ErrorState error={members.error} onRetry={() => members.refetch()} /></div>
          ) : members.data!.length === 0 ? (
            <EmptyState icon={<Users className="h-6 w-6" />} title="No members" description="Invite teammates by their GitHub login." />
          ) : (
            <table className="table-base">
              <thead>
                <tr>
                  <th>Member</th>
                  <th className="w-44">Role</th>
                  <th className="w-32">Joined</th>
                  <th className="w-12" />
                </tr>
              </thead>
              <tbody>
                {members.data!.map((m) => {
                  const self = m.user_id === me.data?.user.id;
                  return (
                    <tr key={m.user_id}>
                      <td>
                        <div className="flex items-center gap-2">
                          <Avatar src={m.avatar_url} login={m.login} size={22} />
                          <span className="font-medium">{m.name ?? m.login}</span>
                          <span className="text-xs text-fg-subtle">@{m.login}</span>
                          {self && <span className="text-2xs text-fg-subtle">(you)</span>}
                        </div>
                      </td>
                      <td>
                        <Tooltip content={adminTip ?? (self ? "You cannot change your own role." : ROLE_INFO[m.role])}>
                          <span>
                            <Select aria-label={`Role for ${m.login}`} className="h-7 w-32 text-xs" value={m.role} disabled={!isAdmin || self} onChange={(e) => update.mutate({ userId: m.user_id, role: e.target.value as Role })}>
                              {ROLES.map((r) => <option key={r} value={r}>{r}</option>)}
                            </Select>
                          </span>
                        </Tooltip>
                      </td>
                      <td className="text-xs"><TimeAgo iso={m.created_at} /></td>
                      <td>
                        <Tooltip content={adminTip ?? (self ? "You cannot remove yourself." : "Remove member")}>
                          <span>
                            <IconButton label={`Remove ${m.login}`} size="sm" disabled={!isAdmin || self} onClick={() => setRemoving(m)}><Trash2 className="h-3.5 w-3.5" /></IconButton>
                          </span>
                        </Tooltip>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </Panel>
      </Page>
      <ConfirmDialog
        open={!!removing}
        onOpenChange={(o) => { if (!o) { setRemoving(null); remove.reset(); } }}
        title="Remove member"
        danger
        confirmLabel="Remove"
        loading={remove.isPending}
        error={remove.error}
        description={<>Remove <b className="text-fg">@{removing?.login}</b> from the organization? Their sessions end immediately.</>}
        onConfirm={() => removing && remove.mutate(removing.user_id, { onSuccess: () => setRemoving(null) })}
      />
    </>
  );
}
