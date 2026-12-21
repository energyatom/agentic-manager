// Story 5.1: the Org route lists the project's teams (team-box tokens). The
// org chart itself is story 2 of this epic.
import type { OrgDto } from "../api/generated/OrgDto";
import { seatWords } from "../app/words";

export function OrgPage({ org }: { org: OrgDto }) {
  return (
    <section className="page">
      <h1 className="page-title">Org</h1>
      {org.teams.length === 0 ? (
        <p className="empty-state">No teams yet</p>
      ) : (
        <ul className="team-list" aria-label="Teams">
          {org.teams.map((team) => (
            <li key={team.id} className="team-box">
              <h2 className="team-name">{team.name}</h2>
              {team.description !== null && <p className="team-description">{team.description}</p>}
              <p className="team-seats">{seatWords(team.seatCount)}</p>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
