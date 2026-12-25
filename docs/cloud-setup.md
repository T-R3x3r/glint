# Connect Glint to a cloud

| Cloud | What you do |
| --- | --- |
| OneDrive, Dropbox | Select *Connect*. Glint uses the tool rclone. An own app key is optional |
| Nextcloud | Select *Connect*, and enter the address of your server |
| MEGA | Install MEGAcmd, and select *Connect* |
| Google Drive | Make an app key one time, and then select *Connect* |

## OneDrive and Dropbox with rclone

These clouds let an app sign in only if the app has an id. The free open source tool rclone
(https://rclone.org, MIT license) has these ids, thus Glint uses it for the sign-in and the uploads.

- Glint asks you before it downloads rclone. The download is 32 MB and comes from rclone.org. Glint
  compares its checksum with the one of the examined version, and starts no other file.
- The page in the browser shows the name rclone. The access includes all files in the cloud,
  because the registration of rclone needs that. Glint uses only the folder `Glint`.
- rclone does not always run in the background. Glint starts it for a sign-in or an upload, and ends
  it five minutes after the last upload. Thus the next upload is faster.
- *Disconnect* deletes the sign-in data on this computer. After the last account, it also deletes
  rclone. To end the access in the cloud also, remove rclone on the page of your account:
  https://account.microsoft.com/privacy/app-access or
  https://www.dropbox.com/account/connected_apps
- A company or a school can block rclone. Ask the administrator, or use an own app key.

## Own app keys

With an own app key, Glint talks directly to the cloud, without rclone. The page in the browser then
shows the name of your registration. Each registration is free and takes 5 to 10 minutes.

- **You use Glint only for yourself:** register it in your account, select the gear symbol of the
  cloud in *Settings > Cloud*, and enter the key. An own key always replaces the built-in way.
- **You publish Glint:** register it one time, and put the ids into `src/cloud/keys.rs`. All
  users then click *Connect* and sign in. The ids are public and not confidential.

### OneDrive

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

### Dropbox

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

### Google Drive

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
| OneDrive, Dropbox with rclone | Read and write all files, through rclone |
| OneDrive with an own key | Read and write files. The permission for only one folder cannot make links |
| Dropbox with an own key | Only the folder `Apps/Glint` |
| Google Drive | Only the files that Glint made |
| MEGA | The complete account, through MEGAcmd |
| Nextcloud | The account, with a password only for Glint that you can delete on the server |

Windows encrypts the sign-in data for your user account in `%LOCALAPPDATA%\Glint\cloud.dat`. The
settings file of rclone is in the same folder, and its password is in `cloud.dat`.
*Disconnect* deletes them and, where the cloud permits it, also ends the access there.
