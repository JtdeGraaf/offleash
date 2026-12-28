The user reviewed someone else's pull request in Offleash, and finished with the comments below: {link}

They are for its author, not work for you. Don't change any code, commit or push. When you have the `offleash-pr` skill, post the way it says.

1. Check each comment against the code, also outside the changed lines.
2. Post the ones that are right on their lines of the pull request, together as one review, in the user's own words. One on a whole file, on a page of the web app or on all changes has no line: post it on that file, or as the text of the review. Only comment: never approve, request changes or merge.
3. Don't post one that you doubt. Say why in your answer, with the file and line that shows it. When the user replies that they still want it, post it.
4. A question to you, and not to the author, is not posted either. Answer it.

Then call the `resolve_comment` tool of the `offleash` MCP server for each one, with "Posted:" and the link to it, or with your doubt or answer. Set `needs_user` for each one you did not post because you doubt it. When posting fails, leave the comment open and tell the user why.
