Hand-written review notes with hand-written answers. Fields are split by a bar:
note | kind of each part | moment in seconds (point, start-end, or - for none) | outcome of each part | values of the edit
Outcomes: edit = a specific change can be proposed, ask = one question is needed, none = nothing to change.
The last field is only in blind.txt.
Every note is about the movie built in tests/common (25 frames a second, 300 seconds, 10 shots).

practice.txt  162 notes used while writing the rules.
heldout.txt   103 notes written and labeled before any rule existed. First run: 99 whole notes right,
              precision 0.972, recall 0.963, and one harmful edit: "Shot 10 should go first" proposed removing shot 10.
              Its misses then improved the rules, so later scores on it prove less.
blind.txt     110 rougher notes written after that and labeled before their first run. First run: 86 whole notes
              right, precision and recall 0.798, 34 edits proposed, none of the wrong
              kind. That set held almost no notes that say "not", "except" or name a thing in the picture, and a
              reviewer then turned 13 of 13 such notes into wrong edits. Its misses then improved
              the rules too. Expect about this on new notes. One person wrote both the notes and the rules.

careful*.txt  Plain requests, and notes that must not become a ready edit. Fields: edit or ask | note | values of the edit.
              Each set was labeled before its first run, by the person who wrote the rules. First runs:
              careful.txt   29 of 30 requests ready, 34 of 40 others became an edit (before the rules in doubt.rs)
              careful2.txt  14 of 20 requests ready, 11 of 47 others became an edit
              careful3.txt  12 of 15 requests ready,  5 of 25 others became an edit
              careful4.txt  13 of 15 requests ready,  0 of 25 others became an edit
              careful5.txt   7 of  8 requests ready, 10 of 14 others became an edit (longer, moved and new titles, late refusals)
              careful6.txt   8 of 10 requests ready,  1 of 16 others became an edit
              The misses of every set then improved the rules, so later scores prove less. Each set that tried a new
              kind of note found new faults, so expect some wrong edits among kinds of notes that no set holds.

levels.txt    Loudness notes with a minus sign, in the form of careful.txt. A minus with no word for a change must be
              asked. First run: 9 of 9 requests ready, 0 of 15 others became an edit.
cancels*.txt  Whole lists in which one note takes back another. Fields: what each note becomes | the notes, split by " // ".
              r ready, h ready but perhaps taken back, q question, w withdrawn, n nothing to do. A plus joins
              the parts of one note. "Harmful" counts a note that was left ready, or taken back, against its label.
              cancels.txt   first run: 50 of 56 lists right, 1 harmful (labels of 5 lists were then corrected)
              cancels2.txt  first run: 43 of 48 lists right, 2 harmful (1 of them only by a wrong label, then corrected)
              cancels3.txt  first run: 29 of 38 lists right, 8 harmful (1 label was then corrected)
              cancels4.txt  first run: 31 of 38 lists right, 5 harmful
              cancels5.txt  first run: 24 of 33 lists right, 7 harmful. 3 of them were a mistake in the code that holds
              a note on unknown words, then repaired. The other 4, such as "On second thoughts, no", are now held.
              Almost every harmful one was a way of taking back that the rules did not know, so the earlier note stayed
              ready. No list took back a note that nobody asked to take back. The misses of every set then improved the
              rules, so expect the first-run numbers on new notes. One person wrote both the notes and the rules.
              Later rounds held the nearest edit on any unclear note, and still missed some. That is gone. "Approve all" now
              makes no edit, so a label "h" only says that the writer may have meant to take that note back. The edit stays
              ready, and waits for its own yes.
              The tests count only notes that were withdrawn, against the label.

takebacks*.txt  One way of taking a note back per line: the number of the note that must not happen | the notes.
              No rule reads these. They show that approving everything makes none of these edits.
              takebacks5.txt was written for this design, before its first run: other notes, several notes, none named, notes above. Two of
              its lines had a table without times, which was not read as a table, and got times after that run.
ordinary*.txt  Lists in which nobody takes anything back.
twenty.txt    Lists of twenty notes, to count clicks. The first three are ordinary, the fourth asks for words, volume and
              color, and the fifth is twenty clean cuts, the worst case.
