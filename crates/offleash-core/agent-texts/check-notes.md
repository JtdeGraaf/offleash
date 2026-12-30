{count} lines of this change look like something the user asked to change before. Look at them now, without asking, so the user doesn't have to say it again:

1. Read them with `check_notes`. A note can have the change that came of it the last time, as an example.
2. Fix each line that the note is right about.
3. Say with `answer_note` why, for each line that the note doesn't fit. A note is a simple search, so it can be wrong. Never change good code only to make a note go away.
4. Use `check_notes` again, until nothing is left.
