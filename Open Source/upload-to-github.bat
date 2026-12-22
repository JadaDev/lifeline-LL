@echo off
setlocal EnableExtensions
title Upload LIFELINE to GitHub (JadaDev/lifeline-LL)

rem This script lives in "Open Source\"; the project is the folder above it.
cd /d "%~dp0.."

set "REPO=https://github.com/JadaDev/lifeline-LL.git"
set "REPO_WEB=https://github.com/JadaDev/lifeline-LL"

rem Commits are authored as this identity. GitHub shows them under the account that owns the email.
set "GIT_NAME=JadaDev-Co"
set "GIT_EMAIL=243933274+JadaDev-Co@users.noreply.github.com"

echo ============================================================
echo  Uploading project to: %REPO_WEB%
echo  From folder:          %cd%
echo  Built binaries and local data are skipped by .gitignore.
echo ============================================================
echo.

rem --- Git is the only requirement ------------------------------------------
where git >nul 2>nul
if errorlevel 1 (
  echo [X] Git is not installed. Install "Git for Windows" from https://git-scm.com/download/win
  echo     then run this again. During install, keep the default options.
  pause & exit /b 1
)

rem --- repository -----------------------------------------------------------
if not exist ".git" (
  echo Initializing a new git repository...
  git init -b main
  if errorlevel 1 ( echo [X] git init failed. & pause & exit /b 1 )
)

git remote get-url origin >nul 2>nul
if errorlevel 1 (
  git remote add origin "%REPO%"
) else (
  git remote set-url origin "%REPO%"
)

rem --- author identity: commit as JadaDev-CO --------------------------------
git config user.name "%GIT_NAME%"
git config user.email "%GIT_EMAIL%"
echo Commits authored as: %GIT_NAME% ^<%GIT_EMAIL%^>
echo.

rem --- commit ---------------------------------------------------------------
echo Staging files...
git add -A
git diff --cached --quiet
if errorlevel 1 (
  git commit -m "Update LIFELINE"
  if errorlevel 1 ( echo [X] commit failed. & pause & exit /b 1 )
) else (
  echo Nothing new to commit - pushing the current state.
)

rem --- push -----------------------------------------------------------------
echo.
echo Pushing to GitHub...
echo The first time, a browser window opens so you can sign in to GitHub. Approve it.
echo.
git push -u origin main
if errorlevel 1 goto :pushfail

echo.
echo [OK] Source is now on %REPO_WEB%
goto :release

:pushfail
echo.
echo [X] Push failed. Most likely one of these:
echo     - the GitHub sign-in window was closed or cancelled - run this again
echo     - the repo already has a file on it ^(for example a README created on GitHub^).
echo       If so, tell the assistant and it will adjust, or start with an EMPTY repo.
echo     - your account cannot write to %REPO_WEB%
pause & exit /b 1

:release
rem --- optional: attach the ready-to-run bundle as a downloadable Release ----
rem This needs the GitHub CLI. It is OPTIONAL - the source upload above already worked.
if not exist "LIFELINE.zip" goto :done
where gh >nul 2>nul
if errorlevel 1 goto :nogh
gh auth status >nul 2>nul
if errorlevel 1 goto :noauth
echo.
echo Publishing LIFELINE.zip as a downloadable release...
gh release view v1.0.0 >nul 2>nul
if errorlevel 1 (
  gh release create v1.0.0 "LIFELINE.zip" --title "LIFELINE v1.0.0" --notes "Controller and Receiver for Windows and Linux. See README.md. Programs are not code-signed; build from source to verify."
) else (
  gh release upload v1.0.0 "LIFELINE.zip" --clobber
)
echo [OK] Release download updated: %REPO_WEB%/releases
goto :done

:nogh
echo.
echo Note: the source is uploaded. To also offer the ready-to-run programs as a download,
echo       upload LIFELINE.zip by hand here:  %REPO_WEB%/releases/new
echo       ^(or install GitHub CLI from https://cli.github.com/ and run this again.^)
goto :done

:noauth
echo.
echo Note: the source is uploaded. To attach LIFELINE.zip automatically, run  gh auth login  once,
echo       then run this again. Or upload it by hand at  %REPO_WEB%/releases/new
goto :done

:done
echo.
echo Done.
pause
