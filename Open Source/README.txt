LIFELINE — upload to GitHub
===========================

Double-click  upload-to-github.bat  to publish this project to:
    https://github.com/JadaDev/lifeline-LL

What it does:
  - Uploads the SOURCE CODE only. Built .exe files and local data are skipped
    by .gitignore. (The ready-to-run LIFELINE.zip can be attached as a Release.)
  - Commits are authored as:  JadaDev-Co <243933274+JadaDev-Co@users.noreply.github.com>
    (GitHub's private no-reply address - attributes to JadaDev-Co, hides your real email)
    GitHub shows the commits under the account that owns that email.

Requirements:
  - Git for Windows  ->  https://git-scm.com/download/win
    (The first push opens a browser so you can sign in to GitHub. Sign in with
     the account that should own the push - your JadaDev-CO login.)
  - GitHub CLI is NOT required. It is only used, if present, to attach
    LIFELINE.zip as a downloadable Release automatically. Without it, the source
    still uploads fine, and you can attach LIFELINE.zip by hand at:
        https://github.com/JadaDev/lifeline-LL/releases/new

Notes:
  - The repo at the link above must already exist and your account must be able
    to write to it.
  - To change the commit name/email, edit GIT_NAME / GIT_EMAIL at the top of
    upload-to-github.bat.
  - Nothing here sends your data anywhere except to your own GitHub repository.
