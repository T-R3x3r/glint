# Connect Glint to a cloud

MEGA and Nextcloud need no registration. OneDrive, Dropbox and Google Drive let an app sign in only
if the app has an id. Each registration is free and takes 5 to 10 minutes.

- **You publish Glint:** register it one time, and put the ids into `src/cloud/keys.rs`. All
  users then click *Connect* and sign in. The ids are public and not confidential.
- **You use Glint only for yourself:** register it in your account, and enter the id in
  *Settings > Cloud*. An own id always replaces the built-in one.

## OneDrive

1. Open https://entra.microsoft.com and sign in. Select *Entra ID > App registrations >
   New registration*. A private Microsoft account can need a free Azure directory first.
2. Name: `Glint`.
3. Supported account types: *Accounts in any organizational directory and personal Microsoft
   accounts*.
4. Redirect URI: select *Public client/native (mobile & desktop)*, and enter

       http://localhost

5. Select *Register*, and copy the *Application (client) ID*.
6. Open *API permissions > Add a permission > Microsoft Graph > Delegated permissions*. Add
   `Files.ReadWrite`, `offline_access`, `openid`, `email` and `profile`.

A client secret is not necessary. The administrator of a company or a school can block apps that
he did not permit.

## Dropbox

1. Open https://www.dropbox.com/developers/apps and select *Create app*.
2. Select *Scoped access* and *App folder*. The name must be unique, for example `Glint` with
   some more letters.
3. On the tab *Permissions*, switch on `account_info.read`, `files.content.write`,
   `sharing.write` and `sharing.read`, and select *Submit*.
4. On the tab *Settings*, add this redirect URI with the slash at its end:

       http://localhost:47815/

5. Set *Allow public clients (Implicit Grant & PKCE)* to *Allow*.
6. Copy the *App key*. The app secret is not necessary.

A new app works only for your own account. *Enable additional users* on the tab *Settings* permits
up to 500 users. When 50 users are connected, Dropbox gives you two weeks to apply for the
production status.

## Google Drive

1. Open https://console.cloud.google.com and make a project.
2. Open *APIs & Services > Library*, and enable the *Google Drive API*.
3. Open *Google Auth Platform*. Fill in the app name and your email address. Audience:
   *External*.
4. Open *Data Access > Add or remove scopes*, and add
   `https://www.googleapis.com/auth/drive.file`. Google does not need to verify an app that uses
   only this scope.
5. Open *Audience*, and select *Publish app*. In the test status, each sign-in ends after 7 days.
6. Open *Clients > Create client*. Application type: *Desktop app*.
7. Copy the *Client ID* and the *Client secret*. The secret of a desktop app is not confidential.

## MEGA

1. Install MEGAcmd from https://mega.io/cmd. MEGA has no sign-in for other apps, thus Glint
   gives the files to this program.
2. Select *Connect* in Glint. In the window of MEGAcmd, enter `login` and your email address.

## Nextcloud

Select *Connect* in Glint, enter the address of your server, and permit the access in the
browser. The server must have https.

## What Glint can do in your account

| Cloud | Access |
| --- | --- |
| OneDrive | Read and write files. The permission for only one folder cannot make links |
| Dropbox | Only the folder `Apps/Glint` |
| Google Drive | Only the files that Glint made |
| MEGA | The complete account, through MEGAcmd |
| Nextcloud | The account, with a password only for Glint that you can delete on the server |

Windows encrypts the sign-in data for your user account in `%LOCALAPPDATA%\Glint\cloud.dat`.
*Disconnect* deletes them and, where the cloud permits it, also ends the access there.
